// Unread sessions (UX-106): this window's copy of `runs.unread_at`, the one
// "finished, not read yet" mark behind the History dot, the Dock badge, the
// Active runs dock and the Running screen. The backend stamps a run when its
// turn ends (`runs::unread`); `list_runs` and the `run:unread` event keep this
// copy in step, and reading a run clears it for every window.
// UX-107: `list_unread_runs` brings every project's marks, so the project tabs,
// the Dock badge and the palette count projects whose History was never opened.
import { defineStore } from 'pinia'
import { reactive } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { isRemoteMode } from '@/lib/ipc/remote'

/** Sent by the backend to every window when a run's unread mark changed. */
export const RUN_UNREAD_EVENT = 'run:unread'

export interface RunUnreadEvent {
  run_id: string
  project_id: string
  unread: boolean
  /** When it became unread; null once read. */
  unread_at: string | null
  /** Marked unread by hand: held in every window showing the run (FX-19). */
  held?: boolean
}

/** A row of `list_unread_runs`. */
interface UnreadRun {
  run_id: string
  project_id: string
  unread_at: string
  status: string
}

/** What the rule (lib/unseenRuns) needs of an unread run this window has no record of. */
export interface UnreadRunInfo {
  project_id: string
  /** Unknown after a `run:unread`: its turn just ended (or it was marked by hand). */
  status?: string
}

export const useUnreadRunsStore = defineStore('unreadRuns', () => {
  /** Run id → when it became unread. */
  const unreadAt = reactive(new Map<string, string>())
  /** Run id → its project and status, for every unread run. */
  const info = reactive(new Map<string, UnreadRunInfo>())
  /**
   * Runs marked unread by hand, in this window or another (`held` on the event):
   * the run open on screen keeps the mark until the user leaves it and opens it
   * again (useSeenWhileViewing). A window that never opens it holds nothing.
   */
  const held = new Set<string>()

  function isUnread(runId: string): boolean {
    return unreadAt.has(runId)
  }

  function apply(runId: string, at: string | null, runInfo?: UnreadRunInfo) {
    if (at) {
      unreadAt.set(runId, at)
      if (runInfo) info.set(runId, runInfo)
    } else {
      unreadAt.delete(runId)
      info.delete(runId)
    }
  }

  /** Take the marks a fresh `list_runs` reports (the database's word). */
  function syncFromList(list: readonly { id: string; project_id: string; status: string; unread_at?: string | null }[]) {
    for (const r of list) apply(r.id, r.unread_at ?? null, { project_id: r.project_id, status: r.status })
  }

  /** Every project's marks at once (the window opened, or the Trash changed). */
  async function loadAll() {
    try {
      const list = await invoke<UnreadRun[]>('list_unread_runs')
      unreadAt.clear()
      info.clear()
      for (const r of list) apply(r.run_id, r.unread_at, { project_id: r.project_id, status: r.status })
    } catch (e) {
      console.warn('[unread] list_unread_runs failed', e)
    }
  }

  /**
   * The user read the run: clear its mark here and in the database, which tells
   * the other windows. A remote-desktop window shows another machine's runs and
   * only clears its own copy.
   */
  function markRead(runId: string) {
    if (!unreadAt.delete(runId)) return
    info.delete(runId)
    if (isRemoteMode()) return
    invoke('set_run_unread', { runId, unread: false }).catch((e) =>
      console.warn('[unread] set_run_unread failed', runId, e),
    )
  }

  /** "Mark as read / unread" chosen by the user; the `run:unread` event updates every window. */
  async function setUnread(runId: string, unread: boolean) {
    if (unread) held.add(runId)
    else held.delete(runId)
    await invoke('set_run_unread', { runId, unread })
  }

  /** "Mark all as read": every unread run of one project. */
  async function markProjectRead(projectId: string) {
    await invoke('mark_project_runs_read', { projectId })
  }

  function isHeld(runId: string): boolean {
    return held.has(runId)
  }

  /** The run was left or opened afresh: reading it clears the mark again. */
  function release(runId: string) {
    held.delete(runId)
  }

  listen<RunUnreadEvent>(RUN_UNREAD_EVENT, (e) => {
    const p = e.payload
    if (!p?.run_id) return
    if (p.unread && p.held) held.add(p.run_id)
    apply(p.run_id, p.unread ? p.unread_at : null, p.project_id ? { project_id: p.project_id } : undefined)
  }).catch(() => {
    // No event bus (outside the Tauri shell): list_runs still brings the marks.
  })
  listen('trash:changed', () => { void loadAll() }).catch(() => {})
  void loadAll()

  return { unreadAt, info, isUnread, syncFromList, loadAll, markRead, setUnread, markProjectRead, isHeld, release }
})
