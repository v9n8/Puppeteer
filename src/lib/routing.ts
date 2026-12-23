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

/** The three QO-NFR13 rates: calls with a model, with an effort, with both. */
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

/** A move of a kind's Codex tier (model slug, effort); null = none. */
export interface RoutingCodexMove {
  from: RoutingTier | null
  to: RoutingTier | null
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
  /** `default` | `auto` | `revert` | `app`. */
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

/** `sonnet/low`; a kind with no tier (`other`) reads `—`. */
export function tierText(tier: RoutingTier | null): string {
  return tier ? `${tier.model}/${tier.effort}` : '—'
}

/** The Claude part of a move; null when only the Codex tier moved. */
function claudeChangeText(c: RoutingChange): string | null {
  const moved = tierText(c.from) !== tierText(c.to)
  if (c.codex && !moved && !c.floor) return null
  const move = `${c.kind}: ${tierText(c.from)} → ${tierText(c.to)}`
  if (!c.floor) return move
  const floor = `≥ ${tierText(c.floor)}`
  return moved ? `${move}, ${floor}` : `${c.kind} ${floor}`
}

/**
 * `test: sonnet/medium → sonnet/low`; a new floor reads `implement ≥ opus/medium`,
 * after the move when the tier moved too; a Codex move reads
 * `implement (codex): gpt-5/medium → gpt-5/high`, after the Claude part when both moved.
 */
export function changeText(c: RoutingChange): string {
  const claude = claudeChangeText(c)
  if (!c.codex) return claude ?? ''
  const codex = `${tierText(c.codex.from)} → ${tierText(c.codex.to)}`
  return claude ? `${claude}, codex ${codex}` : `${c.kind} (codex): ${codex}`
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
  return ['default', 'auto', 'revert', 'app'].includes(source) ? `routing.versions.sources.${source}` : null
}

/**
 * Whether a notice is one to show: the backend hands each out once, and this
 * also keeps the window from showing a version again when the start-up read
 * and the event race.
 */
export function isNewNotice(notice: RoutingNotice | null | undefined, lastShown: number): notice is RoutingNotice {
  return !!notice && Number.isFinite(notice.version) && notice.version > lastShown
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
