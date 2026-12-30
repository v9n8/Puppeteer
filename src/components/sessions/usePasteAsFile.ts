// Long pastes as a `.txt` attachment (#16, RT-26). A text paste longer than the
// project's threshold (Project › Session defaults) is written by the backend to
// `<app data>/pastes/<run id>/paste-<time>.txt` (`save_pasted_text`, RT-25) and
// attached like a picked file. A toast says so, with a button that undoes it (the file
// out, the text into the draft) and a second line naming the key that pastes into the
// message next time (RT-89).
//
// - No run yet (a new session not started): the paste stays plain text. The file
//   lives in the run's folder (removed with the session), and creating a run on a
//   paste would start a session the user has not sent.
// - Saving fails: an error toast and the text goes into the draft after all, so
//   nothing pasted is lost.
//
// ⌘⇧V (macOS) / Ctrl+Shift+V pastes the other way: the opposite of the setting,
// whatever the length (`pasteAction`). macOS fires no `paste` event for it, so the
// keydown reads the clipboard itself (`read_clipboard_text`).
import { invoke } from '@/lib/tauri'
import { IS_MAC } from '@/lib/appMenu'
import { isInvertPasteKey, pasteAction, pasteFileName, pasteKeyLabel } from '@/lib/pasteAsFile'
import { backendErrorText } from '@/lib/backendError'
import type { RunSessionCore } from './useRunSessionCore'

export function usePasteAsFile(
  core: RunSessionCore,
  addPendingFile: (path: string) => void,
  removePendingPath: (path: string) => boolean,
) {
  const { t, toast, project, currentRunId } = core

  /** Put `text` into the textarea at its caret, as the paste would have. */
  function insertIntoDraft(el: HTMLTextAreaElement | null, text: string) {
    if (!el) return
    el.setRangeText(text, el.selectionStart, el.selectionEnd, 'end')
    el.dispatchEvent(new Event('input', { bubbles: true })) // updates the v-model
  }

  /** The toast's button: the file attached for this paste comes off, its text goes into the draft. */
  function undoToDraft(runId: string, path: string, text: string, el: HTMLTextAreaElement | null) {
    // Another run in the composer, the composer gone, or the file sent / removed: the
    // paste is no longer this attachment, so nothing is changed.
    if (currentRunId.value !== runId || !el?.isConnected || !removePendingPath(path)) {
      toast.info(t('run.pasteAsFile.undoGone'), 5000)
      return
    }
    insertIntoDraft(el, text)
    el.focus()
  }

  async function save(runId: string, text: string, el: HTMLTextAreaElement | null, inverted: boolean) {
    try {
      const path = await invoke<string>('save_pasted_text', { runId, text })
      addPendingFile(path)
      toast.success(
        t('run.pasteAsFile.saved', { name: pasteFileName(path), count: text.length }),
        8000,
        { label: t('run.pasteAsFile.undo'), run: () => undoToDraft(runId, path, text, el) },
        // The key that puts the next paste into the message: ⌘⇧V after a plain paste
        // (setting on), the plain ⌘V after ⌘⇧V made the file (setting off).
        t('run.pasteAsFile.directHint', { key: pasteKeyLabel(!inverted, IS_MAC) }),
      )
    } catch (e) {
      toast.error(t('run.pasteAsFile.failed', { error: backendErrorText(e, t) }))
      insertIntoDraft(el, text)
    }
  }

  // One-shot "invert the next paste": WebView2 and WebKitGTK (X11, Wayland) fire one native
  // `paste` right after the Ctrl+Shift+V keydown (AU-33 QA, real OS keystrokes). It carries
  // text only there: an image or a copied file gives an empty paste (see `clipboardImage.ts`).
  let invertNext = false
  const clearInvert = () => { invertNext = false }

  /** Where `text` goes, as `pasteAction` decides; true when it was taken from the browser. */
  function place(text: string, inverted: boolean, el: HTMLTextAreaElement | null, insert: boolean): boolean {
    const runId = currentRunId.value
    const action = pasteAction(text, project.value?.paste_as_file, { inverted, hasRun: !!runId })
    if (action === 'file' && runId) {
      void save(runId, text, el, inverted)
      return true
    }
    if (action === 'draft_no_run') toast.info(t('run.pasteAsFile.needsRun'), 5000)
    if (insert) insertIntoDraft(el, text)
    return false
  }

  /**
   * Called for a paste that carried no image. True when the text was taken (the
   * caller then stops the browser from inserting it).
   */
  function onPaste(e: ClipboardEvent): boolean {
    // Consumes the flag Ctrl+Shift+V set: on WebView2 / WebKitGTK this paste is that one (AU-33 QA).
    const inverted = invertNext
    clearInvert()
    const text = e.clipboardData?.getData('text/plain') ?? ''
    if (!text) return false
    return place(text, inverted, e.target instanceof HTMLTextAreaElement ? e.target : null, false)
  }

  async function pasteFromClipboard(el: HTMLTextAreaElement | null) {
    let text: string | null
    try {
      text = await invoke<string | null>('read_clipboard_text')
    } catch (e) {
      toast.error(t('run.pasteAsFile.readFailed', { error: backendErrorText(e, t) }))
      return
    }
    if (text) place(text, true, el, true)
  }

  /**
   * The composer's keydown, first: true when it was the "paste the other way" shortcut
   * (the caller then stops). Any other key clears a pending one-shot flag.
   */
  function onShortcut(e: KeyboardEvent): boolean {
    if (!isInvertPasteKey(e, IS_MAC)) {
      clearInvert()
      return false
    }
    const el = e.target instanceof HTMLTextAreaElement ? e.target : null
    if (IS_MAC) {
      e.preventDefault()
      void pasteFromClipboard(el)
      return true
    }
    // No preventDefault, so the native paste still fires and reads the flag (seen on WebView2
    // and WebKitGTK, AU-33 QA); the flag also clears on blur.
    invertNext = true
    el?.addEventListener('blur', clearInvert, { once: true })
    return true
  }

  return { onPaste, onShortcut }
}
