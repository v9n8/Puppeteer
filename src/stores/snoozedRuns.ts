// Snoozed sessions (TU-11): this window's copy of `runs.snoozed_until`. The backend
// owns it (`runs::snooze`): `list_runs` (History, the Board) brings it, and the
// `run:snooze` event keeps every window in step when a session is snoozed, comes
// back when due, or comes back because something happened on it.
import { defineStore } from 'pinia'
import { reactive } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { RUN_SNOOZE_EVENT, snoozeIso, undoSnoozeArgs, type RunSnoozePayload, type SnoozeChange } from '@/lib/snooze'

export const useSnoozedRunsStore = defineStore('snoozedRuns', () => {
  /** Run id → when it comes back (UTC ISO). */
  const untilById = reactive(new Map<string, string>())

  function apply(runId: string, until: string | null | undefined) {
    if (until) untilById.set(runId, until)
    else untilById.delete(runId)
  }

  function isSnoozed(runId: string): boolean {
    return untilById.has(runId)
  }

  function until(runId: string): string | null {
    return untilById.get(runId) ?? null
  }

  /** Take the snoozes a fresh `list_runs` / board list reports (the database's word). */
  function syncFromList(list: readonly { id: string; snoozed_until?: string | null }[]) {
    for (const r of list) apply(r.id, r.snoozed_until)
  }

  /** Snooze until `at`; the event updates the other windows. Rejects when the backend refuses. */
  async function snooze(runId: string, at: Date): Promise<SnoozeChange> {
    const change = await invoke<SnoozeChange>('set_run_snooze', { runId, until: snoozeIso(at) })
    apply(runId, change.snoozed_until)
    return change
  }

  /** Bring the session back now, without marking it unread. */
  async function unsnooze(runId: string) {
    await invoke('clear_run_snooze', { runId })
    apply(runId, null)
  }

  /**
   * Undo `change`: the backend puts back the snooze it replaced (if still ahead) and
   * the unread stamp it cleared, unchanged and not held; its events update every window.
   */
  async function undo(change: SnoozeChange) {
    const until = await invoke<string | null>('undo_run_snooze', undoSnoozeArgs(change))
    apply(change.run_id, until)
  }

  listen<RunSnoozePayload>(RUN_SNOOZE_EVENT, (e) => {
    if (e.payload?.run_id) apply(e.payload.run_id, e.payload.snoozed_until)
  }).catch(() => {
    // No event bus (outside the Tauri shell): list_runs still brings the snoozes.
  })

  return { untilById, isSnoozed, until, syncFromList, snooze, unsnooze, undo }
})
