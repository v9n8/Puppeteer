// A session synced in from the CLI (`runs.mirrored`) belongs to the CLI: the
// app never writes into it (the backend refuses to resume it). A prompt typed
// on its card goes to a fork instead, after one confirm (Fork and send). This
// file holds the rules and the refusal shapes the backend sends; the composer
// wiring is components/sessions/useMirroredSend. Kept free of Vue / Tauri / `@/`
// imports so it can be unit-tested with `node --test`.

import { promptTime, type TurnTimeLabel } from './turnTimes.ts'

/** Code `resume_run` / `start_run` refuse a synced session with (`<code>: <detail>`, lib/backendError). */
export const MIRRORED_FORK_REQUIRED = 'mirrored_fork_required'
/** Code of the refusal `fork_run` sends when the CLI went on in another session. */
export const CONTINUED_ELSEWHERE = 'continued_elsewhere'

/** `fork_run` of a synced session the CLI continued in a newer one. */
export interface ContinuedElsewhereRefusal {
  code: 'continued_elsewhere'
  /** The session the CLI continued in. */
  session_id: string
  /** The run of this project that holds that session; null when the app has not synced it. */
  run_id: string | null
}

/** What `invoke('fork_run')` rejects with. */
export type ForkRefusal = string | ContinuedElsewhereRefusal

type Translate = (key: string, params?: Record<string, unknown>) => string

interface SyncedRun {
  mirrored?: boolean
  /** For a synced session: when its transcript last got a message (the CLI's time, not the sync's). */
  last_activity_at?: string | null
}

/** A send from this session's composer forks first (Fork and send); any other session sends as before. */
export function isMirroredRun(run: SyncedRun | null | undefined): boolean {
  return !!run?.mirrored
}

/** The structured refusal, or null for any other error. */
export function continuedElsewhere(err: unknown): ContinuedElsewhereRefusal | null {
  if (!err || typeof err !== 'object') return null
  const obj = err as Record<string, unknown>
  if (obj.code !== CONTINUED_ELSEWHERE || typeof obj.session_id !== 'string') return null
  const runId = obj.run_id ?? null
  if (runId !== null && typeof runId !== 'string') return null
  return { code: CONTINUED_ELSEWHERE, session_id: obj.session_id, run_id: runId }
}

/** When the CLI last wrote the synced session, as a prompt's time shows (`HH:mm`); null when unknown. */
export function cliLastWrite(run: SyncedRun | null | undefined): TurnTimeLabel | null {
  const at = run?.last_activity_at
  return at ? promptTime(Date.parse(at)) : null
}

/** Body of the Fork and send confirm: what the fork takes along, then the CLI's last write when known. */
export function forkSendMessage(run: SyncedRun, t: Translate): string {
  const message = t('mirroredSession.confirm.message')
  const last = cliLastWrite(run)
  return last ? `${message}\n${t('mirroredSession.confirm.lastWrite', { time: last.text })}` : message
}

/**
 * The dialog after a `continued_elsewhere` refusal. `openRunId`: the run Open
 * goes to, null = Close only — the app has not synced that session, or this
 * window (a session pop-out) stays on its one session.
 */
export function continuedDialog(
  refusal: ContinuedElsewhereRefusal,
  canOpen: boolean,
): { message: string; openRunId: string | null } {
  if (!refusal.run_id) return { message: 'mirroredSession.continued.messageMissing', openRunId: null }
  return { message: 'mirroredSession.continued.message', openRunId: canOpen ? refusal.run_id : null }
}
