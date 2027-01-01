// App-wide configuration health as the backend scans it (src-tauri/src/config_health):
// the issue shapes, the /health page's grouping and filters, the sidebar badge,
// the one detection popup and the fix flow. Field names follow the Rust serde
// shape exactly; src/lib/__tests__/fixtures/config-health.json pins it on both
// sides. Imports only types and the pure impactPlan, so node --test loads it directly.
import type { ImpactPlan } from '@/lib/impactPlan'
import type { ImpactConfirmOptions, ImpactResult } from '@/composables/useImpactConfirm'
import { isImpactChanged } from './impactPlan.ts'

export type Severity = 'error' | 'warn' | 'info'

export interface HealthEntity { kind: string; id: string; label: string }

export interface FixAction { kind: string; label_key: string; impact: boolean }

export interface HealthIssue {
  id: string
  check: string
  severity: Severity
  project_id: string | null
  entity: HealthEntity
  /** `configHealth.issue.<variant>`: the strings are `.title` and `.impact` under it. */
  message_key: string
  params: Record<string, string>
  fix: FixAction | null
  /** Route of the setting to change. */
  open_target: string | null
}

export interface HealthReport {
  issues: HealthIssue[]
  scanned_at: string
  /** Issues (any severity) not shown to the user yet (`config_health_mark_seen`). */
  new_issue_ids: string[]
}

/** Payload of `config_health:changed`, sent after every scan. */
export interface HealthChanged {
  errors: number
  warns: number
  infos: number
  new_issue_ids: string[]
  manual: boolean
}

export interface FixResult { issue_id: string; applied: ImpactPlan; report: HealthReport }

export const CONFIG_HEALTH_CHANGED_EVENT = 'config_health:changed'

export type SeverityFilter = 'all' | Severity

/** `projectId` null = the app-wide group; `name` null = no project name resolved. */
export interface IssueGroup { projectId: string | null; name: string | null; issues: HealthIssue[] }

export interface ProjectRef { id: string; name: string }

export function counts(issues: readonly HealthIssue[]): Record<Severity, number> {
  const out: Record<Severity, number> = { error: 0, warn: 0, info: 0 }
  for (const i of issues) out[i.severity] += 1
  return out
}

export function filterBySeverity(issues: readonly HealthIssue[], filter: SeverityFilter): HealthIssue[] {
  return filter === 'all' ? [...issues] : issues.filter((i) => i.severity === filter)
}

function byName(a: IssueGroup, b: IssueGroup): number {
  if (a.name !== null && b.name !== null) return a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
  if (a.name !== null) return -1
  if (b.name !== null) return 1
  return (a.projectId ?? '').localeCompare(b.projectId ?? '')
}

/** App-wide issues first, then projects by name (case-insensitive), then unnamed projects by id. Issue order is kept. */
export function groupIssues(issues: readonly HealthIssue[], projects: readonly ProjectRef[]): IssueGroup[] {
  const names = new Map(projects.map((p) => [p.id, p.name]))
  const appWide: HealthIssue[] = []
  const byProject = new Map<string, HealthIssue[]>()
  for (const issue of issues) {
    if (issue.project_id === null) appWide.push(issue)
    else byProject.set(issue.project_id, [...(byProject.get(issue.project_id) ?? []), issue])
  }
  const groups = [...byProject]
    .map(([projectId, list]): IssueGroup => ({ projectId, name: names.get(projectId) ?? null, issues: list }))
    .sort(byName)
  return appWide.length > 0 ? [{ projectId: null, name: null, issues: appWide }, ...groups] : groups
}

/** `?project=<id>`: that project's group only (none when it has no issue); no id keeps every group. */
export function filterByProject(groups: IssueGroup[], projectId: string | null | undefined): IssueGroup[] {
  return projectId ? groups.filter((g) => g.projectId === projectId) : groups
}

const counted = (i: HealthIssue) => i.severity !== 'info'

/** Errors + warnings of one project: the project card's row (info only shows on the page). */
export function projectIssueCount(issues: readonly HealthIssue[], projectId: string): number {
  return issues.filter((i) => i.project_id === projectId && counted(i)).length
}

/** Sidebar badge: errors + warnings (hidden at 0), red when any error. */
export function healthBadge(issues: readonly HealthIssue[]): { count: number; tone: 'danger' | 'warning' } {
  return { count: issues.filter(counted).length, tone: issues.some((i) => i.severity === 'error') ? 'danger' : 'warning' }
}

/** Errors stay until fixed (the backend refuses to dismiss them too). */
export function canDismiss(issue: HealthIssue): boolean {
  return issue.severity !== 'error'
}

// --- The detection popup ---

export interface PopupState {
  /** Issue ids the open popup lists; empty = closed. */
  pending: string[]
  /** Ids already listed this session, so one never shows twice even if mark_seen failed (a "Later" releases its ids).
   * An id leaves once a report no longer lists it (`prunePopup`), as the backend's seen mark does. */
  shown: string[]
}

export const emptyPopup = (): PopupState => ({ pending: [], shown: [] })

export function shouldPopup(event: Pick<HealthChanged, 'manual' | 'new_issue_ids'>): boolean {
  return !event.manual && event.new_issue_ids.length > 0
}

/** New ids join the one popup; a state with nothing new is returned as is. */
export function mergePopup(state: PopupState, event: Pick<HealthChanged, 'manual' | 'new_issue_ids'>): PopupState {
  if (!shouldPopup(event)) return state
  const fresh = event.new_issue_ids.filter((id) => !state.shown.includes(id))
  if (fresh.length === 0) return state
  return { pending: [...state.pending, ...fresh], shown: [...state.shown, ...fresh] }
}

/** Every way out (Resolve, Ignore, Later) takes the ids, once; only Resolve and Ignore mark them seen. */
export function takePending(state: PopupState): { next: PopupState; ids: string[] } {
  return { next: { ...state, pending: [] }, ids: state.pending }
}

/** "Later": the same ids stay out of the popup this long, unless they go away and come back (`prunePopup`);
 * then the next automatic scan that still reports them shows them again. */
export const POPUP_SNOOZE_MS = 4 * 60 * 60 * 1000

/** The end of a "Later": the ids may join the popup again, yet nothing opens until a scan reports them. */
export function releaseSnoozed(state: PopupState, ids: readonly string[]): PopupState {
  return { ...state, shown: state.shown.filter((id) => !ids.includes(id)) }
}

/** The issue a check that could not run reports instead of its own (the backend's `failed_issue`). */
const FAILED_CHECK = 'health_check_failed'

/** After each report: an id it no longer lists leaves `shown`, so it pops up again if it comes back, the way
 * the backend's prune forgets its seen mark. Open-popup ids stay, and so do the ids of a check that failed
 * this time (its issues are unknown, not gone). Nothing to drop = the same state. */
export function prunePopup(state: PopupState, issues: readonly HealthIssue[]): PopupState {
  const listed = new Set(issues.map((i) => i.id))
  const failed = issues.filter((i) => i.check === FAILED_CHECK && i.params.check).map((i) => `${i.params.check}:`)
  const shown = state.shown.filter(
    (id) => listed.has(id) || state.pending.includes(id) || failed.some((prefix) => id.startsWith(prefix)),
  )
  return shown.length === state.shown.length ? state : { ...state, shown }
}

/** A "Later" timer's ids that no newer Later took over (gone, back, Later again), so each id waits out
 * its newest snooze. `latest` = id → token of its newest Later; the ids returned leave it. */
export function takeOwnSnoozed(latest: Map<string, number>, ids: readonly string[], token: number): string[] {
  const own = ids.filter((id) => latest.get(id) === token)
  for (const id of own) latest.delete(id)
  return own
}

/** After a prune: an id that left `shown` forgets its Later, so the old timer cannot free it once it is back. */
export function dropPrunedSnoozes(latest: Map<string, number>, shown: readonly string[]): void {
  for (const id of latest.keys()) if (!shown.includes(id)) latest.delete(id)
}

/** The event arrives before the refresh that loads its issues: wait for a listed
 * row, so the popup never opens empty. Once a row is loaded it stays open while
 * later scans run. */
export function popupReady(pending: readonly string[], issues: readonly HealthIssue[]): boolean {
  return issues.some((i) => pending.includes(i.id))
}

/** Popup rows: every pending issue that is loaded, in the backend's order (no cap). */
export function popupRows(pending: readonly string[], issues: readonly HealthIssue[]): HealthIssue[] {
  const wanted = new Set(pending)
  return issues.filter((i) => wanted.has(i.id))
}

export const SEVERITY_TONE: Record<Severity, 'error' | 'warning' | 'neutral'> = { error: 'error', warn: 'warning', info: 'neutral' }

/** "1 error · 3 warnings": severities with no row are left out. `text` = the i18n plural of one severity. */
export function popupCountLine(rows: readonly HealthIssue[], text: (severity: Severity, n: number) => string): string {
  const c = counts(rows)
  return (['error', 'warn', 'info'] as const).filter((s) => c[s] > 0).map((s) => text(s, c[s])).join(' · ')
}

export const HEALTH_PATH = '/health'

/** Resolve opens the page filtered to the one project every row belongs to; app-wide or mixed rows open it whole. */
export function popupTarget(rows: readonly HealthIssue[]): { path: string; query?: { project: string } } {
  const ids = new Set(rows.map((i) => i.project_id))
  const [only] = ids
  return ids.size === 1 && only ? { path: HEALTH_PATH, query: { project: only } } : { path: HEALTH_PATH }
}

/** On the page itself the user is already looking at the list: mark it seen instead of opening. */
export function seenOnPage(pending: readonly string[], path: string): boolean {
  return pending.length > 0 && path === HEALTH_PATH
}

// --- Strings ---

export interface TextKey { key: string; params: Record<string, string | number> }

// Engine / provider ids the checks put in params, as the UI names them.
const DISPLAY_NAMES: Record<string, string> = {
  claude: 'Claude', codex: 'Codex', github: 'GitHub', gitlab: 'GitLab', aws: 'AWS', azure: 'Azure',
}

/** The issue's two lines. `has` = the i18n `te`: an unknown variant gets a generic line naming the check.
 * `errorText` (the caller's `backendErrorText`, not imported here) words a backend error the params quote. */
export function issueKeys(
  issue: HealthIssue,
  has: (key: string) => boolean,
  errorText?: (error: string) => string,
): { title: TextKey; impact: TextKey } {
  const base = issue.message_key
  if (!has(`${base}.title`)) {
    const params = { check: issue.check }
    return { title: { key: 'configHealth.unknown.title', params }, impact: { key: 'configHealth.unknown.impact', params } }
  }
  const params: Record<string, string> = { label: issue.entity.label, ...issue.params }
  for (const k of ['engine', 'provider']) if (params[k]) params[k] = DISPLAY_NAMES[params[k]] ?? params[k]
  // A paused schedule's last error may hold an id or a path (`schedule_start_failed: …`).
  if (errorText && params.last_message) params.last_message = errorText(params.last_message)
  // A missing default style still in the Trash can be restored there instead of cleared.
  const inTrash = issue.params.in_trash === 'true' && has(`${base}.impactInTrash`)
  // vue-i18n picks the singular or plural form only from a numeric count; the backend sends every param as a string.
  const shown = /^\d+$/.test(params.count ?? '') ? { ...params, count: Number(params.count) } : params
  return { title: { key: `${base}.title`, params: shown }, impact: { key: `${base}.${inTrash ? 'impactInTrash' : 'impact'}`, params: shown } }
}

// --- Fix flow ---

/** Tauri rejects invoke with the backend's plain string; other code throws an Error. */
export function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e)
}

/** The issue went away before the fix ran (another window, a rescan). */
export function isIssueResolved(e: unknown): boolean {
  return errorText(e).startsWith('issue_resolved:')
}

export type FixOutcome =
  | { status: 'applied'; result: FixResult }
  | { status: 'resolved' }
  | { status: 'cancelled' }
  /** `shown`: the impact dialog already toasted it. */
  | { status: 'failed'; error: string; shown: boolean }

export interface FixDeps {
  preview: (issueId: string) => Promise<ImpactPlan>
  fix: (issueId: string, fingerprint: string | null) => Promise<FixResult>
  confirmImpact: (options: ImpactConfirmOptions<FixResult | null>) => Promise<ImpactResult<FixResult | null>>
  opLabel: string
}

const EMPTY_PLAN: ImpactPlan = { op: '', target_label: '', items: [], blocked: false, fingerprint: '', restore_note: false }

/** `fingerprint` null: nothing was previewed, the backend does not check it. */
async function fixDirect(issueId: string, deps: FixDeps, fingerprint: string | null = null): Promise<FixOutcome> {
  try {
    return { status: 'applied', result: await deps.fix(issueId, fingerprint) }
  } catch (e) {
    return isIssueResolved(e) ? { status: 'resolved' } : { status: 'failed', error: errorText(e), shown: false }
  }
}

/** A fix with dependents shows the impact dialog first; one without (or with an empty plan) applies directly. */
export async function fixIssue(issue: HealthIssue, deps: FixDeps): Promise<FixOutcome> {
  if (!issue.fix) return { status: 'cancelled' }
  if (!issue.fix.impact) return fixDirect(issue.id, deps)
  // issue_resolved is an outcome, not an error: keep it out of the dialog's error toast.
  let resolved = false
  const options: ImpactConfirmOptions<FixResult | null> = {
    preview: async () => {
      try {
        return await deps.preview(issue.id)
      } catch (e) {
        if (!isIssueResolved(e)) throw e
        resolved = true
        return EMPTY_PLAN
      }
    },
    apply: async (fingerprint) => {
      try {
        return await deps.fix(issue.id, fingerprint)
      } catch (e) {
        if (!isIssueResolved(e)) throw e
        resolved = true
        return null
      }
    },
    opLabel: deps.opLabel,
    danger: false,
  }
  const result = await deps.confirmImpact(options)
  if (resolved) return { status: 'resolved' }
  if (result.status !== 'empty') return fromDialog(result)
  const direct = await fixDirect(issue.id, deps, result.fingerprint)
  if (direct.status !== 'failed' || !isImpactChanged(direct.error)) return direct
  // Something got linked since the empty preview (another window, the phone, MCP):
  // show the new plan instead of applying it blind. Once; a second refusal fails.
  const again = await deps.confirmImpact(options)
  if (resolved) return { status: 'resolved' }
  return again.status === 'empty' ? fixDirect(issue.id, deps, again.fingerprint) : fromDialog(again)
}

function fromDialog(result: Exclude<ImpactResult<FixResult | null>, { status: 'empty' }>): FixOutcome {
  switch (result.status) {
    case 'applied': return result.result ? { status: 'applied', result: result.result } : { status: 'resolved' }
    case 'cancelled': return { status: 'cancelled' }
    case 'failed': return { status: 'failed', error: result.error, shown: true }
  }
}
