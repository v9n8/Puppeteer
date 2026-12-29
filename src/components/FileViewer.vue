<script setup lang="ts">
// Self-contained file viewer: loads a project file and renders it (syntax-
// highlighted text, rendered/raw markdown or HTML, images, video, audio, PDF, or an
// "open externally" fallback). Used in a file tab of the Session area
// (sessions/FileTabView) and in the file's own window (FileViewerWindow). Hosts
// add buttons (new window, pin, back to main) via the #actions slot.
//
// This is the shell: toolbar, loading / saving, find, selection, compare. What
// shows the file is a renderer (fileViewer/renderers/*, one lazy chunk each),
// picked by lib/fileKind and registered in fileViewer/registry.
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  FileCode2, AArrowDown, AArrowUp, ExternalLink, FileQuestion, FolderOpen, Pencil, Save, X, Search, ZoomIn, ZoomOut, Columns2,
} from 'lucide-vue-next'
import { convertFileSrc } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import { useOpenExternal } from '@/composables/useOpenExternal'
import { useToast } from '@/composables/useToast'
import { logIgnored } from '@/lib/globalErrors'
import { Button, SegmentedControl } from '@/components/ui'
import ViewerFileName from '@/components/files/ViewerFileName.vue'
import ViewerReloadButton from '@/components/files/ViewerReloadButton.vue'
import { useDiskChange } from '@/composables/useDiskChange'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import type { QuoteSource } from '@/lib/quote'
import { isImeKey } from '@/lib/imeKey'
import { usePageFind } from '@/composables/usePageFind'
import FindBar from '@/components/FindBar.vue'
import CompareFilePicker from '@/components/files/CompareFilePicker.vue'
import TextCompareView from '@/components/files/TextCompareView.vue'
import { useFileCompare } from '@/composables/useFileCompare'
import { useSaveShortcut } from '@/composables/useSaveShortcut'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { useFeaturesStore } from '@/stores/features'
import { isAbsolute } from '@/lib/fileLinks'
import { loadFontPrefs } from '@/lib/appFonts'
import {
  classify, opensInPreview, primaryRenderer, quickLookOn, rendererFor, textFlavor, LARGE_TEXT_MAX_BYTES, QUICKLOOK_FEATURE, type FileKind,
} from '@/lib/fileKind'
import { desktopOs } from '@/lib/terminalApps'
import { rememberEncoding, rememberedEncoding } from '@/lib/viewerEncoding'
import { provideFileViewer } from '@/components/fileViewer/context'
import { useLargeFind } from '@/components/fileViewer/useLargeFind'
import EncodingMenu from '@/components/fileViewer/EncodingMenu.vue'
import { useZoomPan, ZOOM_MIN, ZOOM_MAX } from '@/components/fileViewer/useZoomPan'
import { RENDERERS } from '@/components/fileViewer/registry'
import RendererHost from '@/components/fileViewer/RendererHost.vue'
import { sniffSqlite } from '@/components/fileViewer/sqliteApi'

const props = withDefaults(defineProps<{
  projectPath: string
  path: string
  line?: number | null
  /** Enables the "Compare" button on images (only where a compare host exists,
   *  i.e. the main window — not the bare pop-out viewer). */
  canCompare?: boolean
  /** Where Quote sends a selection (a session the host picked); null = no Quote. */
  quoteTarget?: { label: string; append: (text: string, source: QuoteSource, note?: string) => void } | null
}>(), {
  line: null,
  canCompare: false,
  quoteTarget: null,
})

const emit = defineEmits<{
  /** A file link inside the markdown preview was clicked. */
  'open-file': [path: string, line: number | null]
  /** An http(s)/mailto link inside the markdown preview was clicked. */
  'open-url': [url: string]
  /** Unsaved edits appeared / are gone (the host asks before closing the tab). */
  dirty: [value: boolean]
}>()

const { t } = useI18n()
const { toast } = useToast()
const { openFileInApp, revealFile } = useOpenExternal()
const runsStore = useRunsStore()
const projectsStore = useProjectsStore()
const features = useFeaturesStore()

// ── Viewer state ──────────────────────────────────────────────────────────
const curPath = ref('')
const curLine = ref<number | null>(null)
const content = ref('')
const truncated = ref(false)
const loading = ref(false)
const error = ref<string | null>(null)
const reloading = ref(false)
const kind = ref<FileKind>('text')
// A file whose text read failed but that starts with the SQLite header (no .db extension).
const sqliteMagic = ref(false)
// Whole file size, and the encoding picker: the user's choice (null = detected), what is shown, what detection picked.
const size = ref(0)
const encodingChoice = ref<string | null>(null)
const encodingInUse = ref('')
const encodingDetected = ref('')
// Past the 2 MiB read but paged from disk (large-text renderer): read-only, Tail instead of the disk watch.
const isLarge = computed(() => truncated.value && size.value <= LARGE_TEXT_MAX_BYTES)
const assetUrl = ref('')
const absPath = ref('')
// The code renderer's rows root: Quote reads the selected lines from it.
const codeEl = ref<HTMLElement | null>(null)
// A line the code renderer scrolls to once its rows are shown.
const scrollLine = ref<number | null>(null)
// +1 per file opened: renderers that stay mounted drop per-file state on it.
const loadSeq = ref(0)
const zoomPan = useZoomPan()
const { zoom, resetZoom, zoomIn, zoomOut } = zoomPan

// Scroll container of the preview and raw views; the selection toolbar is scoped to it.
const viewerBodyEl = ref<HTMLElement | null>(null)

const isHtml = computed(() => textFlavor(curPath.value) === 'html')
// Markdown, HTML and CSV are text files that also offer a rendered view.
const previewable = computed(() => textFlavor(curPath.value) !== null)
const mode = ref<'code' | 'preview'>('code')
// The HTML preview is an iframe: out of reach of font size, search and selection.
const htmlPreview = computed(() => isHtml.value && mode.value === 'preview')
// Below htmlPreview: the watch is immediate and its getter reads it. It waits for
// the path's first read (`readPath`): only then is the size known, so a large file
// (Tail polls it instead) never starts the watch.
const readPath = ref('')
const { changedOnDisk, clearDiskChange } = useDiskChange(
  () => (classify(props.path) === 'text' && readPath.value === props.path && !(isLarge.value && !htmlPreview.value) ? props : null),
  { content, truncated, loading, reloading, error, encoding: encodingChoice },
)

// ── Inline editing (text / markdown only) ───────────────────────────────────
// Only plain-text/markdown files that loaded fully (not truncated, no error)
// may be edited in place. Media, binaries and oversized files stay read-only.
const editing = ref(false)
const editContent = ref('')
const saving = ref(false)
const saveError = ref<string | null>(null)
const editable = computed(() =>
  kind.value === 'text' && !truncated.value && !error.value && !loading.value,
)
const dirty = computed(() => editing.value && editContent.value !== content.value)
watch(dirty, (v) => emit('dirty', v))

function startEdit() {
  if (!editable.value) return
  editContent.value = content.value
  saveError.value = null
  editing.value = true
  // Markdown / HTML edits happen against the raw source, not the rendered preview.
  if (previewable.value) mode.value = 'code'
}

function cancelEdit() {
  editing.value = false
  saveError.value = null
}

async function saveEdit() {
  if (saving.value || !editable.value) return
  saving.value = true
  saveError.value = null
  try {
    await runsStore.writeProjectFile(props.projectPath, curPath.value, editContent.value)
    content.value = editContent.value
    clearDiskChange()
    editing.value = false
    // The preview renders the file on disk, so it must re-fetch after a save.
    if (isHtml.value) assetUrl.value = pageUrl(absPath.value)
  } catch (e) {
    saveError.value = backendErrorText(e, t)
  } finally {
    saving.value = false
  }
}

// Adjustable font size (px) for text / markdown.
const fontSize = ref(loadFontPrefs().appSize)
const FONT_MIN = 10
const FONT_MAX = 28
function bumpFontSize(delta: number) {
  fontSize.value = Math.max(FONT_MIN, Math.min(FONT_MAX, fontSize.value + delta))
}

// ── Project file index (for clickable file links in markdown preview) ───────
const projectFileSet = ref<Set<string>>(new Set())
async function loadProjectFiles() {
  if (!props.projectPath) return
  try {
    const entries = await runsStore.listProjectFiles(props.projectPath)
    projectFileSet.value = new Set(entries.filter(e => !e.is_dir).map(e => e.path))
  } catch {
    projectFileSet.value = new Set()
  }
}

// ── Loading ─────────────────────────────────────────────────────────────────
// The asset:// protocol serves media by path, so the WebView caches it by URL
// and would re-show a stale image after the file changes on disk. Append a
// cache-busting query param so every (re)load forces a fresh fetch.
function mediaUrl(abs: string): string {
  return `${convertFileSrc(abs)}?v=${Date.now()}`
}

// HTML previews need their relative sub-resources (stylesheets, scripts, images)
// to resolve, which `convertFileSrc` can't do: it percent-encodes the whole path
// into a single URL segment, so `style.css` next to the file would resolve to the
// asset root. Rebuild the same origin with one encoded segment per path component
// instead — on unix an extra leading slash keeps the decoded path absolute, since
// the asset protocol strips the first `/` before opening the file.
function pageUrl(abs: string): string {
  const { origin } = new URL(convertFileSrc(abs))
  const segments = abs.split(/[\\/]/).filter(Boolean).map(encodeURIComponent)
  const prefix = abs.startsWith('/') ? '//' : '/'
  return `${origin}${prefix}${segments.join('/')}?v=${Date.now()}`
}

async function load() {
  const projPath = props.projectPath
  const path = props.path
  if (!projPath || !path) return
  const abs = isAbsolute(path) ? path : `${projPath}/${path}`
  const seq = ++loadSeq.value
  curPath.value = path
  curLine.value = props.line ?? null
  scrollLine.value = null
  absPath.value = abs
  // Markdown / HTML / CSV open rendered by default unless a specific line was
  // requested (the line-numbered raw view is what can scroll to it).
  mode.value = opensInPreview(path) && !props.line ? 'preview' : 'code'
  error.value = null
  content.value = ''
  truncated.value = false
  size.value = 0
  readPath.value = ''
  encodingInUse.value = ''
  encodingDetected.value = ''
  encodingChoice.value = rememberedEncoding(encodingKey())
  assetUrl.value = ''
  resetZoom()
  editing.value = false
  saveError.value = null
  sqliteMagic.value = false
  const k = classify(path)
  kind.value = k

  // Media, PDF and the fallback screen get the asset URL / path, not the text.
  if (!RENDERERS[primaryRenderer(k)].needsContent) {
    if (k !== 'other') assetUrl.value = mediaUrl(abs)
    loading.value = false
    return
  }

  // HTML stays a text file (editable, line-numbered raw view) but its preview
  // renders the file itself from disk, so it needs an asset URL too.
  if (isHtml.value) assetUrl.value = pageUrl(abs)

  loading.value = true
  try {
    const res = await runsStore.readProjectFile(projPath, path, encodingChoice.value)
    curPath.value = res.path
    // Never render a partial view for oversized files — the large-text view
    // (or the "too large" notice) replaces the misleadingly incomplete text.
    showRead(res)
    readPath.value = path
    clearDiskChange()
  } catch (e) {
    // A binary may be a SQLite database without its extension. The sniff's own
    // error is dropped on purpose: the read error it would replace is the one shown.
    const isSqlite = await sniffSqlite(projPath, path).catch(() => false)
    if (seq !== loadSeq.value) return
    if (isSqlite) {
      sqliteMagic.value = true
      kind.value = 'other'
    } else error.value = backendErrorText(e, t)
  } finally {
    loading.value = false
  }
  if (!error.value && curLine.value) scrollLine.value = curLine.value
}

function showRead(res: Awaited<ReturnType<typeof runsStore.readProjectFile>>) {
  truncated.value = res.truncated
  size.value = res.size ?? 0
  encodingInUse.value = res.encoding ?? ''
  encodingDetected.value = res.detected ?? res.encoding ?? ''
  content.value = res.truncated ? '' : res.content
}

/** The picker's choice is remembered per file for the session. */
function encodingKey(): string {
  return `${props.projectPath}\n${props.path}`
}

function chooseEncoding(name: string | null) {
  rememberEncoding(encodingKey(), name)
  encodingChoice.value = name
  // The large-text renderer re-indexes on its own when the choice changes.
  if (!isLarge.value) void reload()
}

function onOpenInApp() {
  if (absPath.value) openFileInApp(absPath.value, 'fileViewer.openInApp')
}
function onRevealInFolder() {
  if (absPath.value) revealFile(absPath.value, 'fileViewer.reveal')
}
function onOpenInVscode() {
  if (!absPath.value) return
  projectsStore.openInVscode(absPath.value).catch((e) => {
    logIgnored('fileViewer.openVscode', e)
    toast.error(t('files.tree.toastOpenVscodeFailed'), undefined, undefined, backendErrorText(e, t))
  })
}

// Re-read the file from disk, preserving the current view mode / font size /
// scroll position (unlike load(), which resets them on a fresh open).
async function reload() {
  const projPath = props.projectPath
  const path = props.path
  if (!projPath || !path || reloading.value) return
  if (!RENDERERS[primaryRenderer(kind.value)].needsContent) {
    // Re-resolve the asset URL so updated media re-fetches from disk (the PDF
    // renderer re-reads on the new URL).
    if (kind.value !== 'other') assetUrl.value = mediaUrl(absPath.value)
    return
  }
  reloading.value = true
  error.value = null
  editing.value = false
  saveError.value = null
  // Re-point the iframe at a fresh URL so the preview picks up the new content.
  if (isHtml.value) assetUrl.value = pageUrl(absPath.value)
  try {
    const res = await runsStore.readProjectFile(projPath, path, encodingChoice.value)
    curPath.value = res.path
    showRead(res)
    clearDiskChange()
  } catch (e) {
    error.value = backendErrorText(e, t)
  } finally {
    reloading.value = false
  }
}

// ⌘F in a large file searches the backend (only the rows in view are in the DOM).
const find = usePageFind(viewerBodyEl)
const largeFind = useLargeFind(find, {
  projectPath: computed(() => props.projectPath), path: curPath, encoding: encodingChoice,
  active: computed(() => isLarge.value && !htmlPreview.value),
})

// Office / iWork files open in Quick Look on macOS while its switch is on.
const quickLook = computed(() => quickLookOn(desktopOs(navigator.userAgent), features.isOn(QUICKLOOK_FEATURE)))
const rendererId = computed(() => rendererFor({
  kind: kind.value, path: curPath.value, mode: mode.value, truncated: truncated.value, size: size.value, editing: editing.value,
  quickLook: quickLook.value, sqliteMagic: sqliteMagic.value,
}))

provideFileViewer({
  projectPath: computed(() => props.projectPath),
  path: computed(() => props.path),
  curPath, absPath, assetUrl, content, curLine, mode, fontSize, loadSeq, projectFileSet, viewerBodyEl,
  zoom: zoomPan,
  editing, editContent, saveError, codeEl, scrollLine,
  size, encodingChoice, encodingInUse, encodingDetected, largeFind,
  openFile: (path, line) => emit('open-file', path, line),
  openUrl: (url) => emit('open-url', url),
  openInApp: onOpenInApp,
  revealInFolder: onRevealInFolder,
  openInVscode: onOpenInVscode,
})

// Selected text in the file body (rendered markdown or raw source) gets the
// shared selection toolbar; Copy MD maps it back onto the file's text, Quote
// sends it to the host's session.
const selectionSurface = useSelectionSurface({
  el: viewerBodyEl,
  allow: { quote: true, translate: true, copyMd: true },
  markdownSource: () => [content.value],
  // Asked when the bar shows, while the selection still exists: the quote
  // names the file and, in the raw source, the lines it spans.
  quoteTarget: () => {
    const target = props.quoteTarget
    if (!target) return null
    const lines = selectedLines()
    const source: QuoteSource = lines ? { path: quotePath(), lines } : { path: quotePath() }
    return {
      label: target.label,
      append: (text: string, _anchor?: unknown, note?: string) => target.append(text, source, note),
    }
  },
})

/** The file's path as the session sees it: relative to the project when inside. */
function quotePath(): string {
  const root = props.projectPath.replace(/\/$/, '')
  return curPath.value.startsWith(`${root}/`) ? curPath.value.slice(root.length + 1) : curPath.value
}

/** Source lines the selection spans in the raw view; undefined elsewhere. */
function selectedLines(): QuoteSource['lines'] {
  const body = codeEl.value
  const sel = window.getSelection()
  if (!body || !sel || sel.rangeCount === 0) return undefined
  const range = sel.getRangeAt(0)
  const rowOf = (node: Node) =>
    (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>('[data-line]') ?? null
  const startRow = rowOf(range.startContainer)
  const endRow = rowOf(range.endContainer)
  if (!startRow || !endRow || !body.contains(startRow) || !body.contains(endRow)) return undefined
  const start = Number(startRow.dataset.line)
  let end = Number(endRow.dataset.line)
  // A selection ending at the very start of a row (a triple-click) doesn't take
  // that row: nothing of its code is selected.
  const code = endRow.lastElementChild
  if (end > start && code) {
    const head = document.createRange()
    head.setStart(code, 0)
    head.setEnd(range.endContainer, range.endOffset)
    if (!head.toString()) end -= 1
  }
  return { start, end }
}

// A new file replaces the body content — drop any stale selection UI.
watch(() => [props.projectPath, props.path], () => selectionSurface.dismiss())

// ── In-page search (Cmd/Ctrl+F) ─────────────────────────────────────────────
// Full-document find across the rendered body (markdown preview or raw source);
// `find` is created above, next to the large-file find that shares its state.
const { enabled: searchEnabled, open: searchOpen, openFind: openSearch, closeFind: closeSearch } = find

// Content or view mode changed while search is open — recompute against the new
// DOM (old Range objects point at detached nodes). Also once a renderer mounts:
// the first one of a kind arrives a chunk load later than the change itself.
function refreshSearch() {
  if (!searchOpen.value) return
  // Nothing in the parent document to search once the iframe preview takes over.
  if (htmlPreview.value) { closeSearch(); return }
  find.refresh()
}
watch([content, mode, editing], refreshSearch)

// ⌘F comes from App.vue's dispatcher (useFindShortcut); Esc closes from anywhere,
// except the Esc that cancels IME text in the find field.
function onSearchKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape' && searchOpen.value && !isImeKey(e)) {
    e.preventDefault()
    closeSearch()
  }
}

// A new file replaces the body — reset search state.
watch(() => [props.projectPath, props.path], () => {
  find.query.value = ''
  closeSearch()
})

onMounted(() => {
  loadProjectFiles()
  load()
  window.addEventListener('keydown', onSearchKeydown)
})
onUnmounted(() => {
  window.removeEventListener('keydown', onSearchKeydown)
})
watch(() => [props.projectPath, props.path, props.line], () => {
  loadProjectFiles()
  load()
})

const fc = useFileCompare(computed(() => props.projectPath), curPath, editing, () => props.path, loading)
const canSearch = computed(() => (!!content.value || isLarge.value) && !htmlPreview.value && searchEnabled.value)
const findNote = computed(() => {
  if (!isLarge.value) return undefined
  if (largeFind.error.value) return largeFind.error.value
  return largeFind.capped.value ? t('files.viewer.searchCapped', { n: largeFind.count.value }) : undefined
})
const { shortcutLabel } = useSaveShortcut(editing, saveEdit, viewerBodyEl)

defineExpose({ onRevealInFolder, onOpenInApp })
</script>

<template>
  <div class="relative flex flex-col h-full min-h-0 bg-card">
    <!-- Toolbar -->
    <div class="sticky top-0 z-10 flex flex-wrap items-center gap-1.5 border-b border-border min-h-11 pl-3.5 pr-2.5 py-1.5 shrink-0">
      <FileCode2 class="h-4 w-4 text-primary shrink-0" />
      <ViewerFileName :project-path="projectPath" :path="curPath" :can-copy="editable" :can-compare-image="canCompare" @compare="fc.openPicker" />
      <!-- Raw / rendered toggle, only meaningful for markdown and HTML files -->
      <SegmentedControl
        v-if="previewable && !editing && !loading && !error && (content || isHtml)"
        v-model="mode"
        :stretch="false"
        :options="[
          { value: 'preview', label: t('files.viewer.preview') },
          { value: 'code', label: t('files.viewer.raw') },
        ]"
      />
      <!-- Font size controls -->
      <div v-if="(content || isLarge) && !htmlPreview" class="flex items-center rounded-md border border-border overflow-hidden shrink-0">
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.smallerFont')"
          :aria-label="t('files.viewer.smallerFont')"
          :disabled="fontSize <= FONT_MIN"
          @click="bumpFontSize(-1)"
        >
          <AArrowDown class="h-3.5 w-3.5" />
        </button>
        <span class="px-1.5 text-2xs tabular-nums text-muted-foreground border-x border-border select-none">{{ fontSize }}</span>
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.largerFont')"
          :aria-label="t('files.viewer.largerFont')"
          :disabled="fontSize >= FONT_MAX"
          @click="bumpFontSize(1)"
        >
          <AArrowUp class="h-3.5 w-3.5" />
        </button>
      </div>
      <!-- Zoom controls (images & PDF) — mirrors the font-size group for consistency -->
      <div v-if="kind === 'image' || kind === 'pdf'" class="flex items-center rounded-md border border-border overflow-hidden shrink-0">
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.zoomOut')"
          :aria-label="t('files.viewer.zoomOut')"
          :disabled="zoom <= ZOOM_MIN"
          @click="zoomOut"
        >
          <ZoomOut class="h-3.5 w-3.5" />
        </button>
        <button
          class="px-1.5 h-7 text-2xs tabular-nums text-muted-foreground hover:text-foreground border-x border-border select-none cursor-pointer min-w-[3rem]"
          :title="t('files.viewer.resetZoom')"
          :aria-label="t('files.viewer.resetZoom')"
          @click="resetZoom"
        >{{ Math.round(zoom * 100) }}%</button>
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.zoomIn')"
          :aria-label="t('files.viewer.zoomIn')"
          :disabled="zoom >= ZOOM_MAX"
          @click="zoomIn"
        >
          <ZoomIn class="h-3.5 w-3.5" />
        </button>
      </div>
      <!-- Compare this image with another, side by side -->
      <Button
        v-if="kind === 'image' && canCompare"
        variant="ghost"
        size="icon-sm"
        :title="t('files.compare.compareButton')"
        :aria-label="t('files.compare.compareButton')"
        @click="fc.openPicker"
      >
        <Columns2 class="h-3.5 w-3.5" />
      </Button>
      <!-- Toggle the in-page search bar -->
      <Button
        v-if="canSearch"
        variant="ghost"
        size="icon-sm"
        class="shrink-0"
        :class="{ 'bg-primary/15 text-primary': searchOpen }"
        :title="t('files.viewer.searchInFile')"
        :aria-label="t('files.viewer.searchInFile')"
        :aria-pressed="searchOpen"
        @click="searchOpen ? closeSearch() : openSearch()"
      >
        <Search class="h-3.5 w-3.5" />
      </Button>
      <!-- Encoding picker: Auto (detected) or a chosen one, for the raw text and large files -->
      <EncodingMenu
        v-if="kind === 'text' && !loading && !error && !editing && !htmlPreview && (content || isLarge)"
        :in-use="encodingInUse"
        :detected="encodingDetected"
        :choice="encodingChoice"
        @choose="chooseEncoding"
      />
      <!-- Reload the file's latest content from disk (a large file follows it with Tail instead) -->
      <ViewerReloadButton v-if="kind === 'text' && !isLarge" :changed="changedOnDisk" :dirty="dirty" :reloading="reloading" @reload="reload" />
      <!-- Edit toggle (text / markdown files only) -->
      <Button
        v-if="editable && !editing"
        variant="ghost"
        size="icon-sm"
        class="shrink-0"
        :title="t('files.viewer.editFile')"
        :aria-label="t('files.viewer.editFile')"
        @click="startEdit"
      >
        <Pencil class="h-3.5 w-3.5" />
      </Button>
      <!-- Save / cancel controls while editing -->
      <template v-if="editing">
        <Button
          variant="primary"
          size="xs"
          class="shrink-0"
          :title="t('files.viewer.saveChangesShortcut', { key: shortcutLabel })"
          :disabled="saving || !dirty"
          @click="saveEdit"
        >
          <Save class="h-3 w-3" />
          {{ saving ? t('files.viewer.saving') : t('common.save') }}
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          class="shrink-0"
          :title="t('files.viewer.cancelEditing')"
          :aria-label="t('files.viewer.cancelEditing')"
          @click="cancelEdit"
        >
          <X class="h-3.5 w-3.5" />
        </Button>
      </template>
      <div class="h-4 w-px bg-border shrink-0" aria-hidden="true" />
      <!-- Host-supplied chrome controls (full-screen, pop-out, close) -->
      <slot name="actions" />
    </div>

    <!-- Zero-height anchor right under the toolbar, so the floating bars never cover it when it wraps -->
    <div v-if="searchOpen || (fc.pickerOpen.value && fc.kind.value)" class="relative z-20 h-0 shrink-0">
      <!-- Keyed: FindBar reads the find's refs once, at setup -->
      <FindBar
        v-if="searchOpen"
        :key="isLarge ? 'large' : 'page'"
        :find="isLarge ? largeFind : find"
        :note="findNote"
        :placeholder="t('files.viewer.searchPlaceholder')"
        class="absolute top-2 right-4"
      />
      <CompareFilePicker v-if="fc.pickerOpen.value && fc.kind.value" :project-path="projectPath" :path="curPath" :kind="fc.kind.value" class="absolute top-2 right-4" @pick="fc.pick" @close="fc.pickerOpen.value = false" />
    </div>
    <!-- Body -->
    <div ref="viewerBodyEl" class="flex-1 overflow-auto min-h-0">
      <TextCompareView v-if="fc.second.value" :project-path="projectPath" :path="curPath" :content="truncated || error ? null : content" :other="fc.second.value" @close="fc.closeCompare" />
      <div v-else-if="loading" class="p-4 text-xs text-muted-foreground">{{ t('common.loading') }}</div>
      <div v-else-if="error" class="p-6 flex flex-col items-center gap-3 text-center">
        <FileQuestion class="h-10 w-10 text-foreground/30" />
        <div>
          <p class="text-sm font-medium text-destructive mb-1">{{ t('files.viewer.couldNotOpen') }}</p>
          <p class="text-xs text-muted-foreground font-mono break-all max-w-md">{{ error }}</p>
        </div>
        <div class="flex gap-2">
          <Button size="sm" @click="onOpenInApp">
            <ExternalLink class="h-3.5 w-3.5" /> {{ t('files.viewer.openInDefaultApp') }}
          </Button>
          <Button size="sm" variant="outline" @click="onRevealInFolder">
            <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
          </Button>
        </div>
      </div>
      <!-- The file itself: a lazily loaded renderer (fileViewer/registry) -->
      <RendererHost v-else :id="rendererId" :reset-key="loadSeq" @rendered="refreshSearch" />
    </div>
  </div>
</template>
