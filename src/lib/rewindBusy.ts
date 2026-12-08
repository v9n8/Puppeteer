// Rewind refuses while another session runs in the same folder (both would
// write the files at once). `preview_rewind` lists those sessions and
// `rewind_run` refuses with `folder_busy: [...]`; this file reads that list and
// words it for the Rewind dialog and the edit-resend toast. Kept free of Vue /
// Tauri / `@/` imports so it can be unit-tested with `node --test`.

import { rewindErrorKey, rewindStep } from './editResend.ts'

/** A session running in the folder a rewind would write (`preview_rewind` / `rewind_run`). */
export interface BusyRun {
  id: string
  /** As stored; null when the session has none (named by its id then). */
  title: string | null
  /** To open the session; null only if its run row is gone. */
  project_id: string | null
}

type Translate = (key: string, params?: Record<string, unknown>) => string

/** Names shown before the rest is summed up as "and {n} more". */
export const BUSY_NAMES_SHOWN = 3

const FOLDER_BUSY = 'folder_busy'

function stringOrNull(v: unknown): string | null {
  return typeof v === 'string' ? v : null
}

/**
 * The sessions named by a `folder_busy: [...]` refusal. null = not a
 * folder_busy refusal; [] = folder_busy, but no readable list.
 */
export function busyRunsOfError(error: unknown): BusyRun[] | null {
  const text = String(error)
  const colon = text.indexOf(':')
  const code = colon < 0 ? text : text.slice(0, colon)
  if (code !== FOLDER_BUSY) return null
  // Titles may hold ':' too: the detail is everything after the first one.
  const detail = colon < 0 ? '' : text.slice(colon + 1).trim()
  let list: unknown
  try {
    list = JSON.parse(detail)
  } catch {
    return []
  }
  if (!Array.isArray(list)) return []
  return list.flatMap((entry: unknown) => {
    if (!entry || typeof entry !== 'object') return []
    const e = entry as Record<string, unknown>
    if (typeof e.id !== 'string' || !e.id) return []
    return [{ id: e.id, title: stringOrNull(e.title), project_id: stringOrNull(e.project_id) }]
  })
}

/** The session's title, or "Session <first 8 characters of its id>" when it has none. */
export function busyRunLabel(run: BusyRun, t: Translate): string {
  const title = run.title?.trim()
  return title || t('run.rewind.busySession', { id: run.id.slice(0, 8) })
}

/** The sessions to name, and how many are left out. */
export function busyRunsShown(runs: readonly BusyRun[]): { shown: BusyRun[]; more: number } {
  return { shown: runs.slice(0, BUSY_NAMES_SHOWN), more: Math.max(0, runs.length - BUSY_NAMES_SHOWN) }
}

/** "A, B, C and 1 more". */
export function busyNamesText(runs: readonly BusyRun[], t: Translate): string {
  const { shown, more } = busyRunsShown(runs)
  const names = shown.map((r) => busyRunLabel(r, t)).join(', ')
  return more > 0 ? `${names} ${t('run.rewind.busyMore', { n: more })}` : names
}

/** The folder-busy sentence: with the names when known, else the one without. */
export function busyRunsMessage(runs: readonly BusyRun[], t: Translate): string {
  if (!runs.length) return t('run.rewind.busyUnnamed')
  return t('run.rewind.errors.folder_busy', { sessions: busyNamesText(runs, t) })
}

/** Any rewind refusal as text: its own message when known, else as it came. */
export function rewindErrorMessage(error: unknown, t: Translate): string {
  const busy = busyRunsOfError(error)
  if (busy) return busyRunsMessage(busy, t)
  const key = rewindErrorKey(error)
  return key ? t(key) : String(error)
}

/**
 * Why an edited message's Send cannot rewind (the toast), or null when it can:
 * the conversation cannot go back, or another session runs in the folder.
 */
export function editResendRefusal(
  preview: Parameters<typeof rewindStep>[0] & { conversation_reason: string | null; busy_runs?: readonly BusyRun[] },
  t: Translate,
): string | null {
  const step = rewindStep(preview)
  if (step === 'refuse') {
    const reason = t(`run.rewind.reason.${preview.conversation_reason ?? 'engine'}`)
    return t('run.editResend.cannotRewind', { reason })
  }
  return step === 'busy' ? busyRunsMessage(preview.busy_runs ?? [], t) : null
}
