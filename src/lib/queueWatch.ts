// Sent at the quota reset (SE-15): a message the user sent while over the
// budget waits on its queue chip and goes out a minute after the quota resets.
// The app never writes a message of its own (TR-06's "Continue" stays opt-in);
// it only waits. The schedule lives on the queue item (lib/messageQueue); this
// file finds the reset and runs the main window's timer
// (composables/useQueueWatch). Firing only marks the queue due: the usual
// sender (the composer showing the run, else the main window in the
// background) sends it once and checks the budget again.
import type { LimitResumeInfo } from './limitResume.ts'
import { hasLiveWatch, liveWatchAt, pendingWatch, type MessageQueue } from './messageQueue.ts'

/** Same waits as TR-06 (src-tauri/src/runs/limit_resume.rs): FIRE_DELAY, MAX_LATE, MAX_SLEEP. */
export const WATCH_DELAY_MS = 60_000
export const WATCH_MAX_LATE_MS = 24 * 3_600_000
export const WATCH_TICK_MS = 60_000
/** After a start, fire nothing before the plan snapshot had a chance to refresh. */
export const WATCH_FIRST_CHECK_MS = 15_000

/** What `get_run_budget` says for the run's account and engine (the guard's own read). */
export interface RunBudgetStatus {
  is_over: boolean
  reset?: string | null
  rolled_over?: boolean
}

/**
 * When the quota of the run resets, never guessed: the reset detected from
 * the run's blocked turn (TR-06), else the reset of the window the guard finds
 * over. A time already passed is old news and does not count. Null: unknown.
 */
export async function resolveReset(
  src: { limitResume: () => Promise<LimitResumeInfo | null>; budget: () => Promise<RunBudgetStatus | null> },
  now: number,
): Promise<string | null> {
  const ahead = (iso: string | null | undefined) => !!iso && Date.parse(iso) + WATCH_DELAY_MS > now
  const info = await src.limitResume().catch(() => null)
  // `resume_at` is the stored reset itself, not reset + delay (limit_resume.rs `arm`).
  const detected = [info?.reset_at, info?.resume_at].find(ahead)
  if (detected) return detected
  const status = await src.budget().catch(() => null)
  return status?.is_over && !status.rolled_over && ahead(status.reset) ? status.reset ?? null : null
}

/** When to send for `reset`: a minute after it (ISO UTC). Null when it does not parse. */
export function watchAtFromReset(reset: string | null): string | null {
  const at = reset ? Date.parse(reset) : NaN
  return Number.isNaN(at) ? null : new Date(at + WATCH_DELAY_MS).toISOString()
}

/** The budget dialog's three buttons: "Send at" keeps it for `at`; "Send now" overrides; Cancel declines. */
export function budgetDialogResult(pick: 'confirm' | 'alt' | null, at: string): { at: string } | true | null {
  if (pick === 'confirm') return { at }
  return pick === 'alt' ? true : null
}

export interface PendingReset {
  runId: string
  itemId: string
  kind: 'new' | 'refused'
}

/** Queues whose head needs a reset worked out (`pendingWatch`). */
export function pendingResets(queues: Record<string, MessageQueue>): PendingReset[] {
  const out: PendingReset[] = []
  for (const [runId, q] of Object.entries(queues)) {
    const kind = pendingWatch(q)
    if (kind) out.push({ runId, itemId: q.items[0].id, kind })
  }
  return out
}

export interface DueWatch {
  runId: string
  itemId: string
  /** More than 24 h past its time (the app was closed): dropped, not sent. */
  late: boolean
}

/**
 * The schedules whose time came: per run only the head, as a turn end sends
 * one message; never while the run is running (it waits for that turn's end).
 */
export function dueWatches(
  queues: Record<string, MessageQueue>, now: number, isRunning: (runId: string) => boolean,
): DueWatch[] {
  const out: DueWatch[] = []
  for (const [runId, q] of Object.entries(queues)) {
    const head = q.items[0]
    const at = q.hold === 'budget' ? liveWatchAt(head) : null
    if (!at || Date.parse(at) > now || isRunning(runId)) continue
    out.push({ runId, itemId: head.id, late: now - Date.parse(at) > WATCH_MAX_LATE_MS })
  }
  return out
}

export interface QueueWatchDeps {
  queue: {
    queues: Record<string, MessageQueue>
    get(runId: string): MessageQueue
    setHeadWatch(runId: string, itemId: string, kind: 'new' | 'refused', at: string | null): 'over' | null
    fireWatch(runId: string, itemId: string): boolean
    dropLateWatch(runId: string, itemId: string): boolean
  }
  isRunning(runId: string): boolean
  /** The run's project; null when the run is not known (yet). */
  projectOf(runId: string): string | null
  /** Load the session lists until these runs' projects are known (after a start, none are). */
  learnProjects(runIds: string[]): Promise<void>
  /** The run's quota reset (`resolveReset` over the run's IPC reads). */
  resetOf(runId: string, projectId: string): Promise<string | null>
  /** Clear the run's TR-06 arm: a schedule sends the user's own message instead. */
  cancelArm(runId: string): void
  /** Send a due queue the usual way (useQueueAutoSend's turn end). */
  send(runId: string, projectId: string): Promise<void>
  tell(kind: 'over' | 'late', runId: string, projectId: string, at: string | null): void
  /** False until the first plan refresh after a start had its chance. */
  ready(): boolean
  now(): number
}

export function createQueueWatch(deps: QueueWatchDeps) {
  const { queue } = deps
  const resolving = new Set<string>()
  const looked = new Set<string>()

  async function resolveOne({ runId, itemId, kind }: PendingReset, projectId: string) {
    resolving.add(runId)
    try {
      const at = watchAtFromReset(await deps.resetOf(runId, projectId))
      const tell = queue.setHeadWatch(runId, itemId, kind, at)
      if (liveWatchAt(queue.get(runId).items[0])) deps.cancelArm(runId)
      if (tell) deps.tell(tell, runId, projectId, null)
    } catch (e) {
      console.warn('[queueWatch] could not schedule a held message', runId, e)
    } finally {
      resolving.delete(runId)
    }
  }

  /** Work out the reset of every queue head that needs one. */
  async function reconcile(): Promise<void> {
    const jobs: Promise<void>[] = []
    for (const p of pendingResets(queue.queues)) {
      const projectId = deps.projectOf(p.runId)
      if (projectId && !resolving.has(p.runId)) jobs.push(resolveOne(p, projectId))
    }
    await Promise.all(jobs)
  }

  /** Every minute, on wake and on focus: fire what is due, drop what is too late. */
  async function tick(): Promise<void> {
    if (!deps.ready()) return
    const runs = [...pendingResets(queue.queues), ...dueWatches(queue.queues, deps.now(), deps.isRunning)].map((w) => w.runId)
    const unknown = [...new Set(runs)].filter((id) => !deps.projectOf(id) && !looked.has(id))
    if (unknown.length) {
      unknown.forEach((id) => looked.add(id)) // once: a run gone from every list is not looked for each minute
      await deps.learnProjects(unknown).catch((e) => console.warn('[queueWatch] session lists did not load', e))
    }
    await reconcile()
    for (const due of dueWatches(queue.queues, deps.now(), deps.isRunning)) {
      const projectId = deps.projectOf(due.runId)
      if (!projectId) continue
      if (due.late) {
        const at = liveWatchAt(queue.get(due.runId).items[0])
        if (queue.dropLateWatch(due.runId, due.itemId)) deps.tell('late', due.runId, projectId, at)
      } else if (queue.fireWatch(due.runId, due.itemId)) {
        await deps.send(due.runId, projectId).catch((e) => console.warn('[queueWatch] send failed', due.runId, e))
      }
    }
  }

  /** TR-06 armed the run (`limit_resume:changed`): a scheduled message wins, so the arm goes. */
  function limitResumeChanged(runId: string) {
    if (hasLiveWatch(queue.get(runId))) deps.cancelArm(runId)
  }

  return { reconcile, tick, limitResumeChanged }
}
