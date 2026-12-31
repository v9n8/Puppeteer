// How a schedule's last run ended, as the Schedules list shows it: the backend's
// `Schedule.last_run` (src-tauri/src/schedules/last_run.rs) mapped to a chip.
// Free of Vue / `@/` imports so it can be unit-tested with `node --test`.

import { formatRunningDuration } from './runningDuration.ts'

/** `Schedule.last_run`: the run of `last_run_id` as it ended. */
export interface LastRun {
  run_id: string
  status: string
  end_reason: string | null
  started_at: string | null
  /** `runs.finished_at`. */
  ended_at: string | null
  /** A running run blocked on a permission prompt (backend pending store). */
  waiting_permission: boolean
}

export interface LastRunChip {
  /** A `Badge` tone. */
  tone: 'success' | 'running' | 'warning' | 'error'
  /** Under `schedules.lastRun`. */
  key: string
  params: { duration?: string }
}

export interface LastRunChipOptions {
  /**
   * Prompts the live store shows for the run (`liveRuns.sessions.get(id)?.permissionQueue.length`);
   * undefined when this window does not hold the run. When known it wins over
   * `waiting_permission`, which is only as fresh as the last list.
   */
  pendingPermissions?: number
  /** Epoch ms for a running run's duration. */
  now?: number
}

function msBetween(from: string | null, to: number | string | null): number | null {
  if (!from || to === null) return null
  const start = Date.parse(from)
  const end = typeof to === 'number' ? to : Date.parse(to)
  return Number.isNaN(start) || Number.isNaN(end) ? null : end - start
}

function withDuration(tone: LastRunChip['tone'], key: string, plainKey: string, ms: number | null): LastRunChip {
  return ms === null
    ? { tone, key: plainKey, params: {} }
    : { tone, key, params: { duration: formatRunningDuration(ms) } }
}

/**
 * The chip for a schedule's last run; null when there is none (the caller keeps
 * its "last run at" text) or the status is not one a schedule run ends in.
 * A failed run reads "Failed", unless the unattended time / model-call limit
 * stopped it (`failed` with `end_reason` `unattended_time` / `unattended_turns`).
 */
export function lastRunChip(run: LastRun | null, opts: LastRunChipOptions = {}): LastRunChip | null {
  if (!run) return null
  switch (run.status) {
    case 'running': {
      const waiting = opts.pendingPermissions !== undefined ? opts.pendingPermissions > 0 : run.waiting_permission
      if (waiting) return { tone: 'warning', key: 'waitingPermission', params: {} }
      return withDuration('running', 'runningFor', 'running', msBetween(run.started_at, opts.now ?? Date.now()))
    }
    case 'done':
      return withDuration('success', 'doneFor', 'done', msBetween(run.started_at, run.ended_at))
    case 'cancelled':
      if (run.end_reason === 'quota') return { tone: 'warning', key: 'stoppedQuota', params: {} }
      if (run.end_reason === 'app_closed') return { tone: 'warning', key: 'stoppedAppClosed', params: {} }
      return { tone: 'warning', key: 'stopped', params: {} }
    case 'failed':
      if (run.end_reason === 'unattended_time') return { tone: 'error', key: 'stoppedTimeLimit', params: {} }
      if (run.end_reason === 'unattended_turns') return { tone: 'error', key: 'stoppedTurnLimit', params: {} }
      return { tone: 'error', key: 'failed', params: {} }
    default:
      return null
  }
}
