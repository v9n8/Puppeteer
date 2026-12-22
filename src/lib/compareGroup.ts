// Compare across models: one prompt on 2–4 engine / model pairs, each in its own
// worktree. The backend (src-tauri/src/conductor/compare.rs) makes and starts the
// group and merges the pick; this file checks the start form, says whose quota a
// group spends and turns the members into the Compare screen's columns. Kept free
// of Vue / DOM / `@/` imports so it can be unit-tested with `node --test`.

export const MIN_MEMBERS = 2
export const MAX_MEMBERS = 4

export const CMD_PREPARE_COMPARE = 'prepare_compare_group'
export const CMD_START_COMPARE = 'start_compare_group'
export const CMD_GET_COMPARE = 'get_compare_group'
export const CMD_PICK_COMPARE = 'pick_compare_member'
/** Sent when a member's setup / start settled; payload `{ group_id }`. */
export const COMPARE_CHANGED_EVENT = 'compare:changed'

export type CompareEngine = 'claude' | 'codex'

/** vue-i18n's `t`; `plural` picks the form of a `one | many` message. */
type Translate = (key: string, params?: Record<string, unknown>, plural?: number) => string

/** One pair of the start form; `model` / `effort` null = the engine's default. */
export interface CompareMemberDraft {
  engine: string
  model: string | null
  effort?: string | null
}

/** `prepare_compare_group`. */
export interface ComparePrep {
  /** Why a group cannot start here; null = it can. */
  unavailable: 'feature_off' | 'not_git' | null
  /** The account label each engine starts on; null = the CLI's own login. */
  accounts: { claude: string | null; codex: string | null }
}

/** `get_compare_group`: one member, with its usage so far. */
export interface CompareMember {
  id: string
  project_id: string
  engine: string
  model: string | null
  effort: string | null
  status: string
  started_at: string | null
  finished_at: string | null
  archived_at: string | null
  worktree_path: string | null
  /** Why it never ran (setup failure, start refusal). */
  compare_error: string | null
  /** Its setup / start is under way. */
  starting: boolean
  cost_usd: number | null
  total_tokens: number | null
}

/** A run status, or 'starting' / 'not_started' / 'failed' for a member that never ran. */
export type CompareStatus = string

/** One column of the Compare screen. Every unknown value is null, never 0. */
export interface CompareRow {
  id: string
  projectId: string
  label: string
  status: CompareStatus
  durationMs: number | null
  costUsd: number | null
  tokens: number | null
  filesChanged: number | null
  error: string | null
  archived: boolean
  canDiff: boolean
  canPick: boolean
}

export interface CompareFormCheck {
  ok: boolean
  /** i18n key saying why Start is off; null when on. */
  reasonKey: string | null
}

function isEngine(engine: string): engine is CompareEngine {
  return engine === 'claude' || engine === 'codex'
}

/** Whether the start form may start: 2–4 known engines and a prompt. */
export function validateCompareForm(f: { prompt: string; members: readonly CompareMemberDraft[] }): CompareFormCheck {
  if (f.members.length < MIN_MEMBERS) return { ok: false, reasonKey: 'compare.start.tooFew' }
  if (f.members.length > MAX_MEMBERS) return { ok: false, reasonKey: 'compare.start.tooMany' }
  if (f.members.some((m) => !isEngine(m.engine))) return { ok: false, reasonKey: 'compare.start.pickEngine' }
  if (!f.prompt.trim()) return { ok: false, reasonKey: 'compare.start.noPrompt' }
  return { ok: true, reasonKey: null }
}

/**
 * The "Compare across models" entry: hidden while the worktree feature is off
 * (or the backend says so), shown but off with a reason in a project that
 * cannot branch. `prep` null = not read yet: shown, on.
 */
export function compareGate(featureOn: boolean, prep: ComparePrep | null): { visible: boolean; disabledReasonKey: string | null } {
  if (!featureOn || prep?.unavailable === 'feature_off') return { visible: false, disabledReasonKey: null }
  if (prep?.unavailable === 'not_git') return { visible: true, disabledReasonKey: 'compare.gate.notGit' }
  return { visible: true, disabledReasonKey: null }
}

export function engineName(engine: string): string {
  if (engine === 'codex') return 'Codex'
  if (engine === 'claude') return 'Claude'
  return engine
}

/** "N runs will use the quota of A (Claude) and this computer's Codex login." */
export function costWarning(members: readonly CompareMemberDraft[], prep: ComparePrep | null, t: Translate): string {
  const engines = [...new Set(members.map((m) => m.engine).filter(isEngine))]
  const whose = engines.map((engine) => {
    const label = prep?.accounts[engine] ?? null
    const name = engineName(engine)
    return label ? t('compare.start.account', { label, engine: name }) : t('compare.start.cliLogin', { engine: name })
  })
  const n = members.length
  return t('compare.start.costWarning', { n, accounts: whose.join(t('compare.start.and')) }, n)
}

/** "Claude · claude-opus-4-1 · high"; an unset model reads as the engine default. */
export function memberLabel(m: Pick<CompareMember, 'engine' | 'model' | 'effort'>, t: Translate): string {
  const parts = [engineName(m.engine), m.model || t('compare.screen.defaultModel')]
  if (m.effort) parts.push(m.effort)
  return parts.join(' · ')
}

function memberStatus(m: CompareMember): CompareStatus {
  if (m.compare_error) return 'failed'
  if (m.status === 'fetched') return m.starting ? 'starting' : 'not_started'
  return m.status
}

function durationOf(m: CompareMember, nowMs: number): number | null {
  if (!m.started_at) return null
  const start = Date.parse(m.started_at)
  const end = m.finished_at ? Date.parse(m.finished_at) : m.status === 'running' ? nowMs : NaN
  return Number.isFinite(start) && Number.isFinite(end) ? Math.max(0, end - start) : null
}

/**
 * The Compare screen's columns. `diffs`: each member's changed-file count from
 * its worker diff (missing or null = not read). A member that failed keeps its
 * column and its error; the others stay pickable.
 */
export function compareRows(
  members: readonly CompareMember[],
  diffs: Readonly<Record<string, number | null>>,
  nowMs: number,
  t: Translate,
): CompareRow[] {
  return members.map((m) => {
    const status = memberStatus(m)
    const archived = !!m.archived_at
    const canDiff = !!m.worktree_path
    return {
      id: m.id,
      projectId: m.project_id,
      label: memberLabel(m, t),
      status,
      durationMs: durationOf(m, nowMs),
      costUsd: m.cost_usd ?? null,
      tokens: m.total_tokens ?? null,
      filesChanged: diffs[m.id] ?? null,
      error: m.compare_error ?? null,
      archived,
      canDiff,
      canPick: canDiff && !archived && status !== 'running' && status !== 'starting',
    }
  })
}

/** "12s", "3m 4s", "1h 2m"; null → the dash. */
export function formatDuration(ms: number | null): string {
  if (ms === null) return '—'
  const s = Math.floor(ms / 1000)
  if (s < 60) return `${s}s`
  const m = Math.floor(s / 60)
  if (m < 60) return `${m}m ${s % 60}s`
  return `${Math.floor(m / 60)}h ${m % 60}m`
}

/** "$0.42"; null → the dash (Codex reports no price). */
export function formatCost(usd: number | null): string {
  return usd === null ? '—' : `$${usd.toFixed(2)}`
}

/** "12,345"; null → the dash. */
export function formatCount(n: number | null): string {
  return n === null ? '—' : n.toLocaleString('en-US')
}

/** The confirm before "Pick this one": what merges, and what happens to the other runs. */
export function pickConfirmText(
  label: string,
  totals: { files: number; added: number; deleted: number },
  others: { total: number; running: number },
  t: Translate,
): { title: string; message: string; confirmLabel: string } {
  const files = t('conductor.merge.fileCount', { n: totals.files }, totals.files)
  const lines = [t('compare.pick.confirmMessage', { label, files, added: totals.added, deleted: totals.deleted })]
  if (others.total > 0) lines.push(t('compare.pick.archiveOthers', { n: others.total }, others.total))
  if (others.running > 0) lines.push(t('compare.pick.stopRunning', { n: others.running }, others.running))
  return { title: t('compare.pick.confirmTitle'), message: lines.join('\n'), confirmLabel: t('compare.screen.pick') }
}

/** History's compare chip: each group id with its member count. */
export function compareGroupsOf(
  runs: readonly { compare_group_id?: string | null }[],
): Map<string, { groupId: string; size: number }> {
  const groups = new Map<string, { groupId: string; size: number }>()
  for (const run of runs) {
    const id = run.compare_group_id
    if (!id) continue
    const g = groups.get(id) ?? { groupId: id, size: 0 }
    g.size += 1
    groups.set(id, g)
  }
  return groups
}

/** The start form's pairs as the backend takes them (blank model / effort = default). */
export function memberSpecs(members: readonly CompareMemberDraft[]): { engine: string; model: string | null; effort: string | null }[] {
  return members.map((m) => ({ engine: m.engine, model: m.model?.trim() || null, effort: m.effort?.trim() || null }))
}
