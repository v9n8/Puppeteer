// The one toast after auto-Done (src-tauri/src/pr_inbox/auto_done): "Set Done on
// N sessions (PR merged)" with Undo, which puts each run's previous flag back
// (No flag included). Main window only (App.vue), so it shows once however many
// windows are open; the board reloads on the event itself (stores/flagBoard).
import { onBeforeUnmount } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useUndoToast } from '@/composables/useUndoToast'
import { useRunsStore } from '@/stores/runs'
import { useFlagBoardStore } from '@/stores/flagBoard'
import { AUTO_DONE_EVENT, appliedMessage, parseApplied, undoAutoDone } from '@/lib/autoDone'

/** Returns the start: call it once the main window is mounted. */
export function useAutoDoneToast(): () => Promise<void> {
  const { t } = useI18n()
  const { undoable } = useUndoToast()
  const runs = useRunsStore()
  const board = useFlagBoardStore()
  let unlisten: UnlistenFn | null = null

  function onApplied(payload: unknown) {
    const applied = parseApplied(payload)
    if (!applied || applied.runs.length === 0) return
    for (const run of applied.runs) runs.noteRunFlag(run.runId, applied.doneFlagId)
    undoable(appliedMessage(applied.runs.length, (key, params, plural) => t(key, params, plural)), async () => {
      const { failed } = await undoAutoDone(applied.runs, runs.setRunFlag)
      // `set_run_flag` emits no event: the open board reloads by hand.
      board.reloadIfOpen()
      if (failed.length > 0) throw new Error(t('prInbox.autoDone.undoFailed', { n: failed.length }, failed.length))
    })
  }

  onBeforeUnmount(() => unlisten?.())

  return async () => {
    try {
      unlisten = await listen(AUTO_DONE_EVENT, (event) => onApplied(event.payload))
    } catch {
      // Outside the Tauri shell (browser dev): no backend rounds to hear.
    }
  }
}
