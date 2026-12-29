// Settings › Routing (QO-06): the routing report the backend builds from its
// recorded decisions (src-tauri/src/runs/routing/report.rs) and the cells the
// table shows. Kept free of Vue / DOM / `@/` imports so it can be unit-tested
// with `node --test`.

import { formatTokensShort } from './contextLimits.ts'
import { formatDateTime } from './dateFormat.ts'

/** The switches of the section; unset = on, only `"false"` is off. */
export const ROUTING_SWITCHES = ['routing.policy_enabled', 'routing.escalation_enabled', 'routing.auto_update'] as const
export type RoutingSwitch = (typeof ROUTING_SWITCHES)[number]

/** The periods the report offers, in days. */
export const ROUTING_PERIODS = [7, 30] as const
export type RoutingPeriod = (typeof ROUTING_PERIODS)[number]

/** One line of the report: a task kind on one tier of one engine. */
export interface RoutingGroup {
  /** `claude` | `codex`; Claude's lines come first. */
  engine: string
  task_kind: string
  /** Model family (or id); empty = not known. */
  model: string
  /** Empty = not set. */
  effort: string
  runs: number
  /** Runs with a strong signal, a success or a failure: the base of the success rate. */
  counted: number
  successes: number
  avg_tokens: number | null
  retried: number
  by_agent: number
}

/** `Agent` calls of sessions that had a policy, and how many named a model, an effort, both. */
export interface RoutingAdoption {
  calls: number
  with_model: number
  with_effort: number
  with_both: number
}

export interface RoutingReport {
  days: number
  groups: RoutingGroup[]
  adoption: RoutingAdoption
}

/** Whether a switch's stored value is on. */
export function switchOn(value: string | undefined): boolean {
  return (value ?? '').trim() !== 'false'
}

/** `"95%"`, rounded; `"—"` when there is nothing to divide by. */
export function percent(part: number, whole: number): string {
  if (!whole || whole <= 0) return '—'
  return `${Math.round((100 * part) / whole)}%`
}

/** The cells of one table line, in the column order of the section. */
export interface RoutingReportCells {
  engine: string
  kind: string
  model: string
  effort: string
  runs: string
  strong: string
  success: string
  avgTokens: string
  retried: string
  byAgent: string
}

/**
 * One report line as the table shows it. The success rate is over the runs with
 * a strong signal (a sub-agent that only finished, a stopped run or a worker that
 * named no check has none); the retry and the agent's-choice rates are over every run.
 */
export function routingReportCells(g: RoutingGroup): RoutingReportCells {
  return {
    engine: g.engine,
    kind: g.task_kind,
    model: g.model || '—',
    effort: g.effort || '—',
    runs: String(g.runs),
    strong: String(g.counted),
    success: percent(g.successes, g.counted),
    avgTokens: g.avg_tokens == null ? '—' : formatTokensShort(g.avg_tokens),
    retried: percent(g.retried, g.runs),
    byAgent: percent(g.by_agent, g.runs),
  }
}

/** The three adoption rates: calls with a model, with an effort, with both. */
export function adoptionRates(a: RoutingAdoption): { model: string; effort: string; both: string } {
  return {
    model: percent(a.with_model, a.calls),
    effort: percent(a.with_effort, a.calls),
    both: percent(a.with_both, a.calls),
  }
}

// ---- Policy versions (QO-T17; src-tauri/src/runs/routing/update.rs) ----------

export interface RoutingTier {
  model: string
  effort: string
}

/** The counted results a move rests on. */
export interface RoutingBasis {
  samples: number
  successes: number
  failures: number
  /** Successes confirmed by a later check or by the user, not self-graded. */
  objective_successes: number
}

/** A Codex tier: a model slug and an effort; no `model` = effort only (the sub-agent runs on the session's model). */
export interface RoutingCodexTier {
  model?: string
  effort: string
}

/** A move of a kind's Codex tier (model slug, effort); null = none. */
export interface RoutingCodexMove {
  from: RoutingCodexTier | null
  to: RoutingCodexTier | null
  /** The kind's Codex floor moved; absent = unchanged. */
  floor?: RoutingCodexFloorMove | null
}

/** A move of a kind's Codex floor; null = none. */
export interface RoutingCodexFloorMove {
  from: RoutingCodexTier | null
  to: RoutingCodexTier | null
}

/** One task kind's move; `basis` is null for a version made by going back or by the app. */
export interface RoutingChange {
  kind: string
  /** The Claude tier; both null when only the Codex tier moved. */
  from: RoutingTier | null
  to: RoutingTier | null
  basis: RoutingBasis | null
  /** The kind's new floor, when the move set one (the app version, going back). */
  floor?: RoutingTier | null
  /** The kind's Codex tier moved. */
  codex?: RoutingCodexMove | null
  /** Both tiers' cost per accepted result, on every Claude step down the cost test judged (passed or held). */
  cost?: RoutingCostCompare | null
  /** Why a step down was held back: `cost_not_lower` | `cost_data_missing`. */
  held?: string | null
}

export interface RoutingPolicyVersion {
  version: number
  created_at: string
  /** `default` | `auto` | `revert` | `app` | `manual` | `reset` | `model_off`. */
  source: string
  changes: RoutingChange[]
  /** The full policy text new sessions of this version read. */
  text: string
}

/**
 * Changes a recompute found while automatic updates were off, or (`unproven`)
 * step downs it did not apply because no objective result backs them.
 */
export interface RoutingProposal {
  based_on: number
  created_at: string
  changes: RoutingChange[]
  unproven: boolean
  /** Step downs the cost test held back, each with its `held` reason. */
  held?: RoutingChange[]
}

export interface RoutingPolicies {
  /** Newest first: the first is the current one. */
  versions: RoutingPolicyVersion[]
  proposal: RoutingProposal | null
  schedule: RoutingSchedule
}

/** When the policy recomputes on its own; the numbers are the backend's gates. */
export interface RoutingSchedule {
  /** null: never recomputed (or the stored time is unreadable). */
  last_recompute_at: string | null
  /** Counted results finished since the last recompute, as the gate counts them. */
  counted_since: number
  /** Both gates are met: the next check recomputes. */
  due: boolean
  check_every_hours: number
  min_hours_between: number
  min_new_results: number
}

export interface I18nPart {
  key: string
  params: Record<string, string | number>
}

/** The schedule line of the policy versions card, as i18n parts joined by a
 *  space. `button` is the translated "Update now" label, so the line and the
 *  button never name it differently. */
export function scheduleParts(s: RoutingSchedule, autoUpdate: boolean, button: string): I18nPart[] {
  const part = (key: string, params: I18nPart['params'] = {}): I18nPart => ({ key: `routing.schedule.${key}`, params })
  const parts = [part('every', { hours: s.check_every_hours })]
  parts.push(s.last_recompute_at ? part('last', { at: formatDateTime(s.last_recompute_at) }) : part('never'))
  if (s.due) parts.push(part('due'))
  else if (s.last_recompute_at) parts.push(part('waiting', { hours: s.min_hours_between, need: s.min_new_results, n: s.counted_since }))
  else parts.push(part('waitingFirst', { need: s.min_new_results, n: s.counted_since }))
  if (!autoUpdate) parts.push(part('proposalOnly'))
  parts.push(part('skip', { button }))
  return parts
}

/** An automatic version the user has not been told about (`take_routing_notice`). */
export interface RoutingNotice {
  version: number
  changes: RoutingChange[]
}

/** What "Update now" did. */
export type RoutingRecomputed =
  | { result: 'skipped' | 'unchanged' }
  | { result: 'created'; version: number; changes: RoutingChange[] }
  | { result: 'proposed'; changes: RoutingChange[]; unproven: boolean }

/** Emitted by the backend when a recompute made a new version. */
export const ROUTING_UPDATED_EVENT = 'routing:policy_updated'

/** The model of an effort-only Codex tier in the compact text: never a slug (no slug has parentheses). */
export const CODEX_SESSION_TEXT = '(session)'

/** `sonnet/low`; an effort-only Codex tier `(session)/low`; a kind with no tier (`other`) reads `—`. */
export function tierText(tier: RoutingCodexTier | null): string {
  return tier ? `${tier.model ?? CODEX_SESSION_TEXT}/${tier.effort}` : '—'
}

/** The Claude part of a move; null when only the Codex tier moved. */
function claudeChangeText(c: RoutingChange): string | null {
  const moved = tierText(c.from) !== tierText(c.to)
  if (c.codex && !moved && !c.floor) return null
  // `diff` stores a removed floor as no move and no floor (only a saved table removes one).
  if (!moved && !c.floor) return `${c.kind} ≥ —`
  const move = `${c.kind}: ${tierText(c.from)} → ${tierText(c.to)}`
  if (!c.floor) return move
  const floor = `≥ ${tierText(c.floor)}`
  return moved ? `${move}, ${floor}` : `${c.kind} ${floor}`
}

/** The Codex part: its move (none when only its floor moved), then its new floor; a floor that goes with its cell is not repeated. */
function codexChangeText(m: RoutingCodexMove): { move: string | null; floor: string | null } {
  const floor = m.floor && m.to ? `≥ ${tierText(m.floor.to)}` : null
  const moved = tierText(m.from) !== tierText(m.to)
  return { move: moved || !floor ? `${tierText(m.from)} → ${tierText(m.to)}` : null, floor }
}

/**
 * `test: sonnet/medium → sonnet/low`; a new floor reads `implement ≥ opus/medium`,
 * after the move when the tier moved too, and a removed one `docs ≥ —`; a Codex move reads
 * `implement (codex): gpt-5/medium → gpt-5/high`, after the Claude part when both moved,
 * and its floor the same way: `implement (codex) ≥ gpt-5/medium`, `…, ≥ gpt-5/medium`.
 */
export function changeText(c: RoutingChange): string {
  const claude = claudeChangeText(c)
  if (!c.codex) return claude ?? ''
  const { move, floor } = codexChangeText(c.codex)
  if (claude) return `${claude}, codex ${[move, floor].filter(Boolean).join(', ')}`
  if (!move) return `${c.kind} (codex) ${floor}`
  return floor ? `${c.kind} (codex): ${move}, ${floor}` : `${c.kind} (codex): ${move}`
}

/** The `{summary}` of the update toast: every move, `; ` between. */
export function noticeSummary(changes: RoutingChange[]): string {
  return changes.map(changeText).join('; ')
}

/**
 * i18n key of the notice toast: a version with no tier move (the app refreshed
 * the agent instructions only) has no summary to show after the colon.
 */
export function noticeToastKey(notice: RoutingNotice): string {
  return notice.changes.length ? 'routing.notice.updated' : 'routing.notice.updatedText'
}

/** i18n key of the toast after "Update now"; null when the app-wide notice tells (a new version). */
export function recomputedToastKey(done: RoutingRecomputed): string | null {
  if (done.result === 'unchanged') return 'routing.update.unchanged'
  if (done.result === 'proposed') return done.unproven ? 'routing.update.unproven' : 'routing.update.proposed'
  return null
}

/** i18n key of the hint under a proposal: why it was not applied. */
export function proposalHintKey(p: RoutingProposal): string {
  return p.unproven ? 'routing.proposal.unprovenHint' : 'routing.proposal.hint'
}

/** i18n key of a version's source; null for one this build does not know (shown as stored). */
export function sourceLabelKey(source: string): string | null {
  return ['default', 'auto', 'revert', 'app', 'manual', 'reset', 'model_off'].includes(source)
    ? `routing.versions.sources.${source}`
    : null
}

/**
 * Whether a notice is one to show: the backend hands each out once, and this
 * also keeps the window from showing a version again when the start-up read
 * and the event race.
 */
export function isNewNotice(notice: RoutingNotice | null | undefined, lastShown: number): notice is RoutingNotice {
  return !!notice && Number.isFinite(notice.version) && notice.version > lastShown
}

// ---- Current routing table (QO-T43; src-tauri/src/runs/routing/update/manual.rs) ----

/** One task kind's row (policy.rs `KindRule`); `codex` absent or null = none. */
export interface RoutingKindRule {
  kind: string
  tier: RoutingTier | null
  floor: RoutingTier | null
  codex?: RoutingCodexTier | null
  /** The kind's Codex floor; absent or null = none (always none without `codex`). */
  codex_floor?: RoutingCodexTier | null
}

/** A Codex slug that is on, with the efforts it takes (codex_ladder.rs `Rung`). */
export interface RoutingCodexRung {
  slug: string
  efforts: string[]
}

/** The choices an edit may pick now: only models that are on. */
export interface RoutingTableOptions {
  /** Claude families on, ladder order. */
  claude: string[]
  claude_efforts: string[]
  /** Empty when Codex never listed its models or every slug is off: the payload cannot tell. */
  codex: RoutingCodexRung[]
}

/** `get_routing_table`: the current version's table and what editing it needs. */
export interface RoutingTableState {
  version: number
  source: string
  created_at: string
  /** Stored row order. */
  table: RoutingKindRule[]
  auto_update: boolean
  options: RoutingTableOptions
  /** The app's floor per kind as the app means it (even with Opus off): a warning, not a rule. */
  app_floor: Record<string, RoutingTier>
  codex_floor: RoutingTier | null
  /** The newest version the app made: what "Reset to app" starts from; null = none. */
  base: number | null
}

/** `save_routing_table`; not created = the table was unchanged, `version` is the current one. */
export interface RoutingTableSaved {
  version: number
  created: boolean
}

/** `reset_routing_table`; `adjusted` = what moved the app's table off models that are off. */
export interface RoutingTableReset {
  version: number
  created: boolean
  adjusted: RoutingChange[]
}

/** Why a row cannot be saved, mirroring the backend's checks (it still decides). */
export type RoutingRowProblem = 'model_off' | 'codex_off' | 'codex_effort'

/** A row below the app's (Claude) or the Codex floor: allowed, the save asks first. */
export interface RoutingFloorWarning {
  kind: string
  engine: 'claude' | 'codex'
  floor: RoutingTier
}

export const CLAUDE_FAMILIES = ['haiku', 'sonnet', 'opus']
export const CLAUDE_EFFORTS = ['low', 'medium', 'high']
/** codex_ladder.rs `LEVELS`. */
export const CODEX_LEVELS = ['low', 'medium', 'high', 'xhigh']

/**
 * The model value of an effort-only Codex cell ("Same as the session") in the
 * draft and in a select: matches no slug and neither the empty nor the "Choose…" value.
 */
export const CODEX_SESSION = '\u0000session'

/** A tier as a select value: `sonnet/low`, effort only `CODEX_SESSION/low`; none = `''`. */
export function tierValue(t: RoutingCodexTier | null | undefined): string {
  return t ? `${t.model ?? CODEX_SESSION}/${t.effort}` : ''
}

export function parseTierValue(v: string): RoutingCodexTier | null {
  const [model, effort] = v.split('/')
  if (!model || !effort) return null
  return model === CODEX_SESSION ? { effort } : { model, effort }
}

/** A Claude tier's step on the 9-step ladder (update.rs `rung`); -1 for a name it lacks. */
export function tierRank(t: RoutingTier): number {
  const family = CLAUDE_FAMILIES.indexOf(t.model)
  const effort = CLAUDE_EFFORTS.indexOf(t.effort)
  return family < 0 || effort < 0 ? -1 : family * 3 + effort
}

export function codexSlugChoices(o: RoutingTableOptions): string[] {
  return o.codex.map((r) => r.slug)
}

/** The efforts `slug` takes; none for a slug that is not on; every level for an effort-only cell (no slug to ask). */
export function codexEffortChoices(o: RoutingTableOptions, slug: string): string[] {
  if (slug === CODEX_SESSION) return CODEX_LEVELS
  return o.codex.find((r) => r.slug === slug)?.efforts ?? []
}

/**
 * With no Codex slug on (or none listed), what a Codex cell may pick besides
 * "No Codex": only the cell it had. A kept cell is refused once every listed
 * slug is off, while clearing it is always accepted.
 */
export function codexKeepOrClear(original: RoutingCodexTier | null | undefined): string[] {
  return original ? [tierValue(original)] : []
}

/** A Codex level's rank; one outside the known levels ranks as `medium` (active.rs `level_rank`). */
function codexLevelRank(level: string): number {
  const i = CODEX_LEVELS.indexOf(level)
  return i < 0 ? 1 : i
}

/**
 * The effort after picking a slug: the one before if the slug takes it, else
 * its nearest level, tie → higher (active.rs `nearest_effort`); with none
 * before, as if it were `medium`.
 */
export function codexEffortFor(efforts: string[], prev: string | null): string | null {
  const want = prev ?? 'medium'
  if (efforts.includes(want)) return want
  const rank = codexLevelRank(want)
  const dist = (l: string) => Math.abs(codexLevelRank(l) - rank)
  return efforts.reduce<string | null>((best, l) => {
    if (best === null || dist(l) < dist(best) || (dist(l) === dist(best) && codexLevelRank(l) > codexLevelRank(best))) return l
    return best
  }, null)
}

/**
 * The first problem of each row that blocks the save, in the backend's order
 * (manual.rs `check_row`). An empty Codex list is not checked: it may only
 * mean Codex never listed its models, where the backend keeps an unchanged cell.
 * A Default below its Minimum is not one: the draft clears it (routingTableEdit.ts).
 */
export function rowProblems(table: RoutingKindRule[], o: RoutingTableOptions): Record<string, RoutingRowProblem> {
  const out: Record<string, RoutingRowProblem> = {}
  for (const r of table) {
    const problem = rowProblem(r, o)
    if (problem) out[r.kind] = problem
  }
  return out
}

function rowProblem(r: RoutingKindRule, o: RoutingTableOptions): RoutingRowProblem | null {
  if ([r.tier, r.floor].some((t) => t && !o.claude.includes(t.model))) return 'model_off'
  if (!r.codex || !o.codex.length) return null
  return codexProblem(r.codex, o) ?? (r.codex_floor ? codexProblem(r.codex_floor, o) : null)
}

/** A Codex cell or floor on a slug that is not on, or with an effort the slug does not take (effort only: one of the levels). */
function codexProblem(t: RoutingCodexTier, o: RoutingTableOptions): RoutingRowProblem | null {
  if (!t.model) return CODEX_LEVELS.includes(t.effort) ? null : 'codex_effort'
  const rung = o.codex.find((c) => c.slug === t.model)
  if (!rung) return 'codex_off'
  return rung.efforts.includes(t.effort) ? null : 'codex_effort'
}

/**
 * Kinds whose Codex tier the app seeds effort only (the session's model), so they
 * are not held to its Codex floor. Kept in step with `LIGHT_KINDS` in
 * `src-tauri/src/runs/routing/app_version.rs`.
 */
export const LIGHT_CODEX_KINDS = ['search', 'docs']

/**
 * Rows below the app's floor (tier or floor missing or lower: the floor is what
 * keeps a recompute from going below it) or below the app's Codex floor (another
 * slug than the list's head, or a lower effort; not on {@link LIGHT_CODEX_KINDS}).
 */
export function floorWarnings(
  table: RoutingKindRule[],
  appFloor: Record<string, RoutingTier>,
  codexFloor: RoutingTier | null,
): RoutingFloorWarning[] {
  const out: RoutingFloorWarning[] = []
  for (const r of table) {
    const floor = appFloor[r.kind]
    const below = (t: RoutingTier | null) => !t || tierRank(t) < tierRank(floor)
    if (floor && (below(r.tier) || below(r.floor))) out.push({ kind: r.kind, engine: 'claude', floor })
    const c = LIGHT_CODEX_KINDS.includes(r.kind) ? null : r.codex
    if (codexFloor && c && (c.model !== codexFloor.model || codexLevelRank(c.effort) < codexLevelRank(codexFloor.effort))) {
      out.push({ kind: r.kind, engine: 'codex', floor: codexFloor })
    }
  }
  return out
}

/** Row by row; a Codex cell or floor absent equals none. */
export function sameTable(a: RoutingKindRule[], b: RoutingKindRule[]): boolean {
  const key = (r: RoutingKindRule) =>
    [r.kind, tierValue(r.tier), tierValue(r.floor), tierValue(r.codex), tierValue(r.codex_floor)].join('|')
  return a.length === b.length && a.every((r, i) => key(r) === key(b[i]))
}

const TABLE_ERROR_CODES = [
  'routing_table_invalid', 'routing_kind_unknown', 'routing_kind_duplicate', 'routing_kind_missing', 'routing_model_off',
  'routing_below_floor', 'routing_codex_off', 'routing_codex_effort', 'routing_codex_below_floor', 'routing_base_missing',
]

/** The backend's `"<code>:<kind>: …"` (or `"<code>: …"`) of a refused save / reset, as an i18n key; else null. */
export function routingTableErrorKey(err: unknown): { key: string; kind: string } | null {
  const m = /^(routing_[a-z_]+)(?::([^:\s]+))?: /.exec(String(err instanceof Error ? err.message : err))
  if (!m || !TABLE_ERROR_CODES.includes(m[1])) return null
  return { key: `routing.table.errors.${m[1]}`, kind: m[2] ?? '' }
}

// ---- Cost per accepted result (QO-T35; src-tauri/src/runs/routing/cost.rs, calibration.rs) ----

/** A report line's cost, keyed like `RoutingGroup`. Chains are a first pass and its rework rounds. */
export interface RoutingGroupCost {
  engine: string
  task_kind: string
  model: string
  effort: string
  chains: number
  /** Chains that ended accepted or failed; unresolved ones are left out of cost and count. */
  resolved: number
  accepted: number
  /** List-price USD equivalent (`ce$`) of the resolved chains. */
  cost_usd: number
  /** Null while nothing was accepted. */
  cost_per_accepted: number | null
  rounds_per_accepted: number | null
  /** Share of the chains' rows whose cost was measured, 0–100. */
  coverage_pct: number
}

/** One plan window of an account: dollars per 1 % of the window; null = not calibrated. */
export interface RoutingWindowK {
  /** `five_hour` | `seven_day` | `seven_day_opus` | `seven_day_sonnet`. */
  window: string
  dollars_per_point: number | null
  cycles: number
  /** The cycles disagree by more than 2×: likely use outside the app on the same login. */
  uncertain: boolean
}

export interface RoutingAccountK {
  engine: string
  /** Null = the engine's shared / legacy login. */
  account_id: string | null
  label: string
  is_default: boolean
  windows: RoutingWindowK[]
}

export interface RoutingCosts {
  groups: RoutingGroupCost[]
  calibration: RoutingAccountK[]
}

/** Both tiers of a step down that passed the cost test; USD in millionths. */
export interface RoutingCostCompare {
  from_cpa_micros: number | null
  to_cpa_micros: number | null
  from_chains: number
  to_chains: number
  from_coverage_pct: number
  to_coverage_pct: number
}

/** The unit of the "Cost / accepted" column: list-price USD, or % of a plan window. */
export const ROUTING_COST_UNITS = ['usd', 'five_hour', 'seven_day'] as const
export type RoutingCostUnit = (typeof ROUTING_COST_UNITS)[number]

/** The cost line of a report line; null when none was recorded. */
export function groupCostOf(costs: RoutingGroupCost[] | undefined, g: RoutingGroup): RoutingGroupCost | null {
  return (
    costs?.find((c) => c.engine === g.engine && c.task_kind === g.task_kind && c.model === g.model && c.effort === g.effort) ??
    null
  )
}

/** The account a % is read on: the engine's default account, else its shared / legacy login. */
export function referenceAccount(calibration: RoutingAccountK[] | undefined, engine: string): RoutingAccountK | null {
  const own = (calibration ?? []).filter((a) => a.engine === engine)
  return own.find((a) => a.is_default) ?? own.find((a) => a.account_id == null) ?? null
}

/** Dollars per 1 % of a window on an account; null when not calibrated. */
export function windowK(account: RoutingAccountK | null, window: string): number | null {
  const k = account?.windows.find((w) => w.window === window)?.dollars_per_point
  return k != null && k > 0 ? k : null
}

/** `$0.57` (`<$0.01` below a cent); `—` when not known. */
export function usdText(usd: number | null | undefined): string {
  if (usd == null || !Number.isFinite(usd)) return '—'
  if (usd > 0 && usd < 0.01) return '<$0.01'
  return `$${usd.toFixed(2)}`
}

/**
 * A cost per accepted result in the chosen unit: `$0.57`, or `0.8 %` of a window
 * (the dollars over the window's dollars per point `k`, an estimate); `—` when
 * the cost or `k` is missing.
 */
export function costCell(cpa: number | null | undefined, unit: RoutingCostUnit, k: number | null): string {
  if (unit === 'usd') return usdText(cpa)
  if (cpa == null || !Number.isFinite(cpa) || k == null || k <= 0) return '—'
  return `${(cpa / k).toFixed(1)} %`
}

/** The unit options; a % option is disabled while no engine's reference account has `k` for it. */
export function unitOptions(calibration: RoutingAccountK[] | undefined): { value: RoutingCostUnit; disabled: boolean }[] {
  const engines = [...new Set((calibration ?? []).map((a) => a.engine))]
  return ROUTING_COST_UNITS.map((value) => ({
    value,
    disabled: value !== 'usd' && !engines.some((e) => windowK(referenceAccount(calibration, e), value) != null),
  }))
}

/** The three cost cells of a report line, in the column order of the section. */
export function routingCostCells(
  c: RoutingGroupCost | null,
  unit: RoutingCostUnit,
  k: number | null,
): { cpa: string; rounds: string; resolved: string } {
  if (!c) return { cpa: '—', rounds: '—', resolved: '—' }
  return {
    cpa: costCell(c.cost_per_accepted, unit, k),
    rounds: c.rounds_per_accepted == null ? '—' : c.rounds_per_accepted.toFixed(1),
    resolved: `${c.resolved}/${c.chains} · ${c.coverage_pct}%`,
  }
}

const HELD_REASONS = ['cost_not_lower', 'cost_data_missing']

/** i18n key of why a step down was held back; null when not held (or a reason this build does not know). */
export function heldReasonKey(c: RoutingChange): string | null {
  return c.held && HELD_REASONS.includes(c.held) ? `routing.cost.held.${c.held}` : null
}

/** `{ from: '$0.60', to: '$0.57' }` of a step's cost test. */
export function costStepParams(cost: RoutingCostCompare): { from: string; to: string } {
  const usd = (micros: number | null) => usdText(micros == null ? null : micros / 1_000_000)
  return { from: usd(cost.from_cpa_micros), to: usd(cost.to_cpa_micros) }
}
