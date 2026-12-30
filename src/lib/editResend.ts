// "Edit and resend" a sent message (UX-30): its text, quotes and images go
// back into the composer; Send rewinds the session to just before that message
// (runs::rewind, as "Rewind to here") and sends the edit as a new message. The
// composer's own draft waits aside until the edit is sent or cancelled. Kept
// free of Vue / Tauri / `@/` imports so it can be unit-tested with `node --test`.

import { draftFromSentPrompt, type DraftQuote, type RunQuote } from './quote.ts'
import { backendErrorText } from './backendError.ts'

interface EditableRun {
  status: string
  engine: string
  role?: string | null
  conductor_run_id?: string | null
  /** Synced from the CLI: the app never writes into it (lib/mirroredSession). */
  mirrored?: boolean
}

type Translate = (key: string, params?: Record<string, unknown>) => string

/**
 * Whether a session offers "Rewind to here" now: only where Rewind takes the
 * conversation back, a stopped Claude / Codex session that has run. Any
 * message carrying a turn can be rewound to (the turn row checks). Never a
 * session synced from the CLI: the app does not write into it, it forks it.
 */
export function canRewind(run: EditableRun | null | undefined, busy: { running: boolean; sending: boolean }): boolean {
  if (!run || run.mirrored || busy.running || busy.sending) return false
  return (
    (run.engine === 'claude' || run.engine === 'codex') &&
    run.status !== 'running' &&
    run.status !== 'fetched'
  )
}

/**
 * Whether a session offers "Edit and resend" now. It rewinds the conversation,
 * so only where [`canRewind`]; not a Conductor worker, whose conductor drives it.
 */
export function canEditResend(run: EditableRun | null | undefined, busy: { running: boolean; sending: boolean }): boolean {
  return canRewind(run, busy) && run?.role !== 'worker' && !run?.conductor_run_id
}

interface ImageLike {
  media_type: string
  data: string
}

/** A sent message as its bubble shows it. */
export interface SentMessage {
  /** The prompt text as sent: quotes (blockquotes) first, then what was typed. */
  text: string
  /** Its quotes as saved (`list_run_quotes`), if any. */
  quotes: readonly RunQuote[]
  images?: readonly ImageLike[]
}

/** What the composer holds while editing `sent`: the typed text, the quotes as cards, the images. */
export function editDraftOf(
  sent: SentMessage,
  newId: () => string,
): { text: string; quotes: DraftQuote[]; images: ImageLike[] } {
  const { text, quotes } = draftFromSentPrompt(sent.text, sent.quotes, newId)
  return { text, quotes, images: (sent.images ?? []).map(({ media_type, data }) => ({ media_type, data })) }
}

/** The message being edited, and the draft set aside for it. */
export interface EditSession<D> {
  runId: string
  /** Turn the message's prompt line carries: the rewind goes back to just before it. */
  turn: number
  /** Its place among the session's messages (1-based); null when unknown. */
  number: number | null
  /** The composer's draft from before the edit, given back when it ends. */
  stash: D
  /** The rewind is done: Send now only sends (a failed send is not rewound twice). */
  rewound: boolean
}

/**
 * Start editing a message. Editing another message of the same session keeps
 * the draft set aside the first time: the composer holds an edit by then.
 */
export function beginEdit<D>(
  current: EditSession<D> | null,
  target: { runId: string; turn: number; number: number | null },
  composerDraft: D,
): EditSession<D> {
  const stash = current && current.runId === target.runId ? current.stash : composerDraft
  return { ...target, stash, rewound: false }
}

/**
 * End an edit (sent or cancelled): the draft to put back into the composer.
 * During the edit the store holds the draft set aside, with this window's
 * writes paused, so a `stored` draft that `differ`s from it is another
 * window's newer one: that one, else the one set aside.
 */
export function endEdit<D>(session: EditSession<D>, stored: D, differ: (a: D, b: D) => boolean): D {
  return differ(stored, session.stash) ? stored : session.stash
}

/**
 * What Send does with a rewind preview (`preview_rewind`):
 * - 'refuse': the conversation cannot go back (engine, a newer session, the
 *   message not in the log). Resending would only add a message after the old
 *   one, so nothing is rewound or sent.
 * - 'rewind': rewind straight away (files are never touched).
 */
export function rewindStep(preview: { conversation: boolean }): 'refuse' | 'rewind' {
  return preview.conversation ? 'rewind' : 'refuse'
}

/** Refusals of `preview_rewind` / `rewind_run` with a message of their own (`run.rewind.errors.*`). */
export const REWIND_ERRORS = ['run_active', 'log_changed', 'cannot_rewind'] as const

/** The message key of a rewind refusal; null for any other error (shown as is). */
export function rewindErrorKey(error: unknown): string | null {
  const code = String(error).split(':')[0]
  return (REWIND_ERRORS as readonly string[]).includes(code) ? `run.rewind.errors.${code}` : null
}

/** Any rewind refusal as text: its own message when known, else as it came. */
export function rewindErrorMessage(error: unknown, t: Translate): string {
  const key = rewindErrorKey(error)
  return key ? t(key) : backendErrorText(error, t)
}

/** Why an edited message's Send cannot rewind (the toast), or null when it can. */
export function editResendRefusal(
  preview: { conversation: boolean; conversation_reason: string | null },
  t: Translate,
): string | null {
  if (rewindStep(preview) === 'rewind') return null
  const reason = t(`run.rewind.reason.${preview.conversation_reason ?? 'engine'}`)
  return t('run.editResend.cannotRewind', { reason })
}
