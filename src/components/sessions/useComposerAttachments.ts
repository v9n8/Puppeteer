// Images and files attached to the composer's draft: pasted, picked or dragged
// in. Images go inline (base64), other files by absolute path. Split out of
// useRunComposer, whose draft persistence reads and refills these lists.
import { ref } from 'vue'
import { invoke as localInvoke } from '@tauri-real/core'
import { invoke } from '@/lib/tauri'
import { clipboardImageError, isLinuxAgent, wantsNativeImage } from '@/lib/clipboardImage'
import { open as openFileDialog } from '@tauri-apps/plugin-dialog'
import type { ImageAttachment } from '@/lib/streamEvents'
import type { RunSessionCore } from './useRunSessionCore'
import { usePasteAsFile } from './usePasteAsFile'

interface PendingImage extends ImageAttachment {
  id: string
  url: string // data URL for the thumbnail preview
}

interface PendingFile {
  id: string
  name: string
  path: string
}

export function useComposerAttachments(core: RunSessionCore) {
  const { t, toast } = core

  // ── Pasted / attached images in the composer ──────────────────────────────
  const pendingImages = ref<PendingImage[]>([])
  let imageSeq = 0

  const MAX_IMAGE_BYTES = 10 * 1024 * 1024 // ~10MB per image, matches engine limits
  const IS_LINUX = isLinuxAgent(navigator.userAgent)

  // ── Dragged-in files referenced by path ───────────────────────────────────
  // Non-image files are attached by absolute path (not embedded); the agent opens
  // them via its Read/Edit tools. See SRS FR-002/FR-004.
  const pendingFiles = ref<PendingFile[]>([])
  let fileSeq = 0
  // Whether an OS file is being dragged over the window (drives the dropzone hint).
  const isDraggingFile = ref(false)

  // Extensions we treat as inline images (base64 + thumbnail). Everything else is
  // attached by path.
  const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp)$/i

  // Push a raw-base64 image onto the pending strip, rebuilding the data URL used
  // for the thumbnail preview. Shared by paste, file-picker and drag-drop paths.
  function pushPendingImage(media_type: string, data: string) {
    pendingImages.value.push({
      id: `img-${imageSeq++}`,
      media_type,
      data,
      url: `data:${media_type};base64,${data}`,
    })
  }

  // Read a File/Blob into a base64 attachment and add it to the pending strip.
  function addImageFile(file: File | null) {
    if (!file || !file.type.startsWith('image/')) return
    if (file.size > MAX_IMAGE_BYTES) {
      toast.error(t('run.imageTooLarge', { size: MAX_IMAGE_BYTES / 1024 / 1024 }))
      return
    }
    const reader = new FileReader()
    reader.onload = () => {
      const url = String(reader.result || '')
      const comma = url.indexOf(',')
      if (comma < 0) return
      pushPendingImage(file.type, url.slice(comma + 1))
    }
    reader.readAsDataURL(file)
  }

  // Handle a batch of absolute paths from a drag-drop (or the file picker): images
  // are read to base64 through the backend (frontend fs scope can't reach arbitrary
  // paths); other files are attached by reference. An image that can't be inlined
  // (e.g. over the size limit) falls back to a path reference so it isn't lost.
  async function addDroppedPaths(paths: string[]) {
    for (const path of paths) {
      if (IMAGE_EXT_RE.test(path)) {
        try {
          const img = await invoke<{ media_type: string; data: string }>('read_file_base64', { path })
          pushPendingImage(img.media_type, img.data)
        } catch (e) {
          toast.info(t('run.imageAttachedByPath', { error: String(e) }))
          addPendingFile(path)
        }
      } else {
        addPendingFile(path)
      }
    }
  }

  const pasteAsFile = usePasteAsFile(core, addPendingFile)

  function addPendingFile(path: string) {
    if (pendingFiles.value.some((f) => f.path === path)) return // dedupe (BR-004)
    const name = path.split(/[/\\]/).pop() || path
    pendingFiles.value.push({ id: `file-${fileSeq++}`, name, path })
  }

  function removePendingFile(id: string) {
    pendingFiles.value = pendingFiles.value.filter((f) => f.id !== id)
  }

  // Attach files via the native picker (second entry point alongside drag-drop).
  // Returns absolute paths, consistent with the drag-drop flow.
  async function onPickFiles() {
    const selected = await openFileDialog({ multiple: true, directory: false })
    if (!selected) return
    const paths = Array.isArray(selected) ? selected : [selected]
    await addDroppedPaths(paths)
  }

  function takePendingFilePaths(): string[] {
    const paths = pendingFiles.value.map((f) => f.path)
    pendingFiles.value = []
    return paths
  }

  // Append dropped file references to the outgoing prompt as absolute paths so the
  // agent can Read/Edit them. Literal backticked paths (not `@mentions`) — the
  // sidecar stream mode doesn't expand `@`, and both engines accept absolute paths.
  function composePrompt(text: string, paths: string[]): string {
    if (!paths.length) return text
    const list = paths.map((p) => `- \`${p}\``).join('\n')
    const block = `${t('run.attachFileLabel')}\n${list}`
    return text ? `${text}\n\n${block}` : block
  }

  // Capture images pasted into the textarea (Cmd+V from a screenshot, etc.).
  function onComposerPaste(e: ClipboardEvent) {
    const items = e.clipboardData?.items
    if (!items) return
    let handled = false
    for (const item of items) {
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        const file = item.getAsFile()
        if (file) { addImageFile(file); handled = true }
      }
    }
    // Only swallow the paste when it actually carried an image, so text pastes
    // (and mixed paste) still land in the textarea; a long text paste becomes a
    // `.txt` attachment (RT-26).
    if (handled || pasteAsFile.onPaste(e)) e.preventDefault()
    else if (wantsNativeImage({ types: [...(e.clipboardData?.types ?? [])], text: e.clipboardData?.getData('text/plain') ?? '', files: e.clipboardData?.files.length ?? 0 }, IS_LINUX)) void pasteNativeImage()
  }

  // WebKitGTK gives a pasted image to no `paste` event (see `clipboardImage.ts`).
  async function pasteNativeImage() {
    try {
      const img = await localInvoke<{ media_type: string; data: string } | null>('read_clipboard_image')
      if (img) pushPendingImage(img.media_type, img.data)
    } catch (e) {
      const kind = clipboardImageError(e)
      if (kind === 'tooLarge') toast.error(t('run.imageTooLarge', { size: MAX_IMAGE_BYTES / 1024 / 1024 }))
      else if (kind === 'timeout') toast.error(t('run.clipboardImageTimeout'))
      else toast.error(t('run.pasteAsFile.readFailed', { error: String(e) }))
    }
  }

  function removePendingImage(id: string) {
    pendingImages.value = pendingImages.value.filter((img) => img.id !== id)
  }

  function takePendingImages(): ImageAttachment[] {
    const imgs = pendingImages.value.map(({ media_type, data }) => ({ media_type, data }))
    pendingImages.value = []
    return imgs
  }

  return {
    pendingImages, pendingFiles, isDraggingFile, pushPendingImage, addDroppedPaths, pasteAsFile, addPendingFile,
    removePendingFile, onPickFiles, takePendingFilePaths, composePrompt, onComposerPaste, removePendingImage,
    takePendingImages,
  }
}
