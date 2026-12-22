// Types and pure rules of the GitHub Mentions screen (GithubMentionsView,
// stores/githubMentions, the sidebar badge). No Vue, no i18n calls, unit-tested
// with `node --test src/lib/__tests__/githubMentions.test.mjs`.

/** Broadcast by the backend after each round, mute or open (Rust `UPDATED_EVENT`). */
export const MENTIONS_UPDATED_EVENT = 'github-mentions://updated'
export const MENTIONS_FEATURE = 'code_hosting.mentions'
export const MENTIONS_PATH = '/mentions'
/** `MentionAccountError.code` of a token that cannot read notifications. */
export const MISSING_SCOPE_CODE = 'missing_notifications_scope'

export type MentionKind = 'issue' | 'pr' | 'discussion'

/** Mirrors the Rust `MentionRow`. */
export interface MentionRow {
  key: string
  thread_key: string
  account_id: string
  account_label: string
  owner: string
  repo: string
  kind: MentionKind
  number: number | null
  title: string
  mentioner: string | null
  /** Plain text from GitHub (third party): render with `{{ }}` only. */
  excerpt: string | null
  html_url: string
  mentioned_at: string
  marker: string
  mapped: boolean
  project_id: string | null
  repo_id: string | null
  run_id: string | null
  run_project_id: string | null
  muted: boolean
  opened: boolean
}

export interface MentionAccountError {
  account_id: string
  account_label: string
  code: string | null
  message: string
}

export interface MuteEntry {
  scope: 'thread' | 'repo'
  key: string
  label: string
  at: string
}

export interface CachedMentions {
  rows: MentionRow[]
  errors: MentionAccountError[]
  muted: MuteEntry[]
  /** Empty before the first round. */
  fetched_at: string
}

export interface MentionCheck {
  run_id: string
  project_id: string
  /** First message to start the run with; null = already linked, just open it. */
  goal: string | null
}

type Dated = Pick<MentionRow, 'mentioned_at'>

/** Newest mention first (a copy). RFC 3339 UTC strings compare as text. */
export function sortMentions<T extends Dated>(rows: readonly T[]): T[] {
  return [...rows].sort((a, b) => (a.mentioned_at < b.mentioned_at ? 1 : a.mentioned_at > b.mentioned_at ? -1 : 0))
}

/** The rows the list shows: not muted, newest first. */
export function visibleMentions<T extends Dated & Pick<MentionRow, 'muted'>>(rows: readonly T[]): T[] {
  return sortMentions(rows.filter(r => !r.muted))
}

/** The sidebar badge: shown rows whose current mention was not opened yet. */
export function mentionBadgeCount(rows: readonly Pick<MentionRow, 'muted' | 'opened' | 'mentioned_at'>[]): number {
  return visibleMentions(rows).filter(r => !r.opened).length
}

/** The in-flight key of a row's Check with AI: one per (account, issue / PR). */
export function checkKey(row: Pick<MentionRow, 'key'>): string {
  return row.key
}

export type RowAction = 'view' | 'busy' | 'check' | 'unmapped' | 'discussion'

/** What the row's AI button does: open the linked session, wait for a start,
 * start one, or stay disabled (repo in no project, or a discussion). */
export function rowAction(
  row: Pick<MentionRow, 'key' | 'kind' | 'mapped' | 'run_id'>,
  busy: ReadonlySet<string>,
): RowAction {
  if (row.run_id) return 'view'
  if (row.kind === 'discussion') return 'discussion'
  if (!row.mapped) return 'unmapped'
  return busy.has(checkKey(row)) ? 'busy' : 'check'
}

/** Accounts whose token cannot read notifications (`scope`) vs any other failure. */
export function splitErrors<T extends Pick<MentionAccountError, 'code'>>(errors: readonly T[]): { scope: T[], failed: T[] } {
  return {
    scope: errors.filter(e => e.code === MISSING_SCOPE_CODE),
    failed: errors.filter(e => e.code !== MISSING_SCOPE_CODE),
  }
}

/** "Nobody mentioned you": only when every account answered and nothing shows. */
export function showEmpty(
  rows: readonly Pick<MentionRow, 'muted' | 'mentioned_at'>[],
  errors: readonly unknown[],
  roundError: string | null,
): boolean {
  return !roundError && errors.length === 0 && visibleMentions(rows).length === 0
}

/** A served list older than the one shown (a broadcast arriving after a newer
 * refresh answer): it must not replace it. `fetched_at` is RFC 3339 in UTC. */
export function isStaleRound(shown: string | null, incoming: string): boolean {
  return shown !== null && incoming < shown
}
