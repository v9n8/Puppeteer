// "Re-sync from transcript" (RT-16, #19): rebuild a session's log from the engine's
// transcript (`resync_run`). Shared by the History / header menu and the Board card.
import { invoke } from '@/lib/tauri'

/** The confirm dialog: says what a rebuild drops (lines only the app's log holds). */
export function resyncConfirmOptions(t: (key: string) => string) {
  return {
    title: t('run.resync.confirmTitle'),
    message: t('run.resync.confirmMessage'),
    confirmLabel: t('run.resync.confirm'),
  }
}

/**
 * Rebuild `runId`'s log. `unchanged`: the transcript had nothing new, so the log was kept
 * as it was (RT-52).
 */
export async function resyncRun(runId: string): Promise<{ unchanged: boolean }> {
  const out = await invoke<{ transcript_path: string; unchanged: boolean }>('resync_run', { runId })
  return { unchanged: out.unchanged }
}
