// Unread sessions (UX-106): this window's copy of `runs.unread_at`, the one
// "finished, not read yet" mark behind the History dot, the Dock badge, the
// Active runs dock and the Running screen. The backend stamps a run when its
// turn ends (`runs::unread`); `list_runs` and the `run:unread` event keep this
// copy in step, and reading a run clears it for every window.
import { defineStore } from 'pinia'
import { reactive } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { isRemoteMode } from '@/lib/ipc/remote'

/** Sent by the backend to every window when a run's unread mark changed. */
export const RUN_UNREAD_EVENT = 'run:unread'

export interface RunUnreadEvent {
  run_id: string
  unread: boolean
  /** When it became unread; null once read. */
  unread_at: string | null
}

export const useUnreadRunsStore = defineStore('unreadRuns', () => {
  /** Run id → when it became unread. */
  const unreadAt = reactive(new Map<string, string>())

  function isUnread(runId: string): boolean {
    return unreadAt.has(runId)
  }

  function apply(runId: string, at: string | null) {
    if (at) unreadAt.set(runId, at)
    else unreadAt.delete(runId)
  }

  /** Take the marks a fresh `list_runs` reports (the database's word). */
  function syncFromList(list: readonly { id: string; unread_at?: string | null }[]) {
    for (const r of list) apply(r.id, r.unread_at ?? null)
  }

  /**
   * The user read the run: clear its mark here and in the database, which tells
   * the other windows. A remote-desktop window shows another machine's runs and
   * only clears its own copy.
   */
  function markRead(runId: string) {
    if (!unreadAt.delete(runId)) return
    if (isRemoteMode()) return
    invoke('set_run_unread', { runId, unread: false }).catch((e) =>
      console.warn('[unread] set_run_unread failed', runId, e),
    )
  }

  listen<RunUnreadEvent>(RUN_UNREAD_EVENT, (e) => {
    const p = e.payload
    if (p?.run_id) apply(p.run_id, p.unread ? p.unread_at : null)
  }).catch(() => {
    // No event bus (outside the Tauri shell): list_runs still brings the marks.
  })

  return { unreadAt, isUnread, syncFromList, markRead }
})
