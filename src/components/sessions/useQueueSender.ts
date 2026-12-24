// Whether this window sends the Queue of the run on screen (UX-210): only that
// window may edit a queued chip, since the other one's edit would be overtaken by
// the sender's turn end sending the old text. The rule is composerWindowLabel, the
// same one every drain checks (useComposerQueue `ownsQueue`), so the pencil never
// disagrees with who sends. Asked again when the run changes, when a tracked window
// opens or closes (lib/tray WINDOWS_CHANGED), and when the other sending window
// closes (its opener may be gone, so nobody announces it). A failed lookup counts
// as "this window sends", as in `ownsQueue`: read-only never comes from an error.
import { onScopeDispose, ref, watch, type Ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { WebviewWindow, getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { composerWindowLabel } from '@/lib/quoteAppend'
import { WINDOWS_CHANGED } from '@/lib/windowsOverlay'

export function useQueueSender(currentRunId: Ref<string | null>): Ref<boolean> {
  const sendsQueue = ref(true)
  let checkSeq = 0
  const watchedWindows = new Set<string>()
  async function checkSender() {
    const seq = ++checkSeq
    const runId = currentRunId.value
    let here: string
    try {
      here = getCurrentWebviewWindow().label
    } catch {
      sendsQueue.value = true // outside the Tauri shell: this is the only window
      return
    }
    if (!runId) {
      sendsQueue.value = true
      return
    }
    let sender: string
    try {
      sender = await composerWindowLabel(runId)
    } catch (e) {
      console.warn('[useQueueSender] sender window lookup failed', runId, e)
      if (seq === checkSeq) sendsQueue.value = true
      return
    }
    if (seq !== checkSeq) return
    sendsQueue.value = here === sender
    if (sender === here || watchedWindows.has(sender)) return
    watchedWindows.add(sender)
    const win = await WebviewWindow.getByLabel(sender).catch(() => null)
    if (!win) {
      watchedWindows.delete(sender)
      return
    }
    void win.once('tauri://destroyed', () => {
      watchedWindows.delete(sender)
      void checkSender()
    }).catch(() => watchedWindows.delete(sender))
  }
  watch(currentRunId, () => void checkSender(), { immediate: true })

  let unlisten: (() => void) | null = null
  let disposed = false
  listen(WINDOWS_CHANGED, () => void checkSender())
    .then((off) => (disposed ? off() : void (unlisten = off)))
    .catch(() => { /* outside the Tauri shell */ })
  onScopeDispose(() => {
    disposed = true
    unlisten?.()
  })
  return sendsQueue
}
