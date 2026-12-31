// Pure helpers behind the Activity tab of a server (components/servers/ServerActivity.vue): the
// `vps_run` log rows the app reads with `list_server_commands`, newest first, a page at a time.

export const ACTIVITY_PAGE = 50

/** `noExit`: ssh timed out, was stopped or could not start (the log keeps no exit code then). */
export type CommandOutcome = 'ok' | 'failed' | 'noExit'

/** The subset of the store's ServerCommand these helpers read. */
export interface CommandRowLike {
  ok: boolean
  exit_code: number | null
  project_id: string | null
  project_name: string | null
  run_id: string | null
}

export function commandOutcome(row: Pick<CommandRowLike, 'ok' | 'exit_code'>): CommandOutcome {
  if (row.ok) return 'ok'
  return row.exit_code === null ? 'noExit' : 'failed'
}

/** `850 ms` under a second, else seconds with one decimal in the UI locale (`1.2 s`, `1,2 s`). */
export function formatCommandDuration(ms: number, locale: string): string {
  const value = Number.isFinite(ms) && ms > 0 ? Math.round(ms) : 0
  if (value < 1000) return `${value} ms`
  const seconds = new Intl.NumberFormat(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(value / 1000)
  return `${seconds} s`
}

/** The rows shown so far plus the next page, without a row twice (rows of one millisecond). */
export function appendPage<T extends { id: string }>(shown: readonly T[], page: readonly T[]): T[] {
  const seen = new Set(shown.map((row) => row.id))
  return [...shown, ...page.filter((row) => !seen.has(row.id))]
}

/** Where the next page starts: after the last row shown. The id splits rows of one millisecond. */
export function pageCursor(shown: readonly { id: string; created_at: string }[]): { before: string; beforeId: string } | null {
  const last = shown[shown.length - 1]
  return last ? { before: last.created_at, beforeId: last.id } : null
}

/** Only a full page can have older rows behind it. */
export function hasMore(page: readonly unknown[], limit = ACTIVITY_PAGE): boolean {
  return page.length > 0 && page.length >= limit
}

/** The Session a row came from, when it has a run; a Project in the Trash still links. */
export function sessionTarget(row: Pick<CommandRowLike, 'project_id' | 'run_id'>): { projectId: string; runId: string } | null {
  return row.project_id && row.run_id ? { projectId: row.project_id, runId: row.run_id } : null
}

/** The live Project's name; a dash once it is in the Trash, gone, or never known. */
export function projectLabel(row: Pick<CommandRowLike, 'project_name'>): string {
  return row.project_name || '—'
}
