// Schedules drawer, section "Runs with" (engine, account, model, effort) and the issue
// chips of the list: what a pin check finding says and where it shows, kept pure so
// __tests__/scheduleRunWith.test.mjs covers it. No Vue / i18n imports, so node loads it.

import { effortLevelsFor } from './engineOptions.ts'
import type { ScheduleForm, ScheduleIssue } from './schedules.ts'

export type RunWithField = ScheduleIssue['field']
export type IssueTone = 'warning' | 'destructive'
type PinForm = Pick<ScheduleForm, 'project_id' | 'engine' | 'account_id' | 'model' | 'effort'>

/** The form value each issue field is about. */
const FORM_KEY: Record<RunWithField, 'engine' | 'account_id' | 'model' | 'effort'> = {
  engine: 'engine',
  account: 'account_id',
  model: 'model',
  effort: 'effort',
}
/** The form key of a field; undefined for one this editor does not know (a later backend). */
const formKey = (field: string) => (Object.prototype.hasOwnProperty.call(FORM_KEY, field) ? FORM_KEY[field as RunWithField] : undefined)

export const NEEDS_LOGIN = 'schedule_account_needs_login'
const ENGINE_REASONS = ['cli_missing', 'unknown_engine', 'no_model']
const ENGINE_NAME: Record<string, string> = { claude: 'Claude', codex: 'Codex' }

export interface IssueText {
  key: string
  params: Record<string, string>
}

export interface IssueView {
  /** The row's chip (short). */
  chip: IssueText
  /** The sentence under the field in the drawer. */
  field: IssueText
  tone: IssueTone
  /** The account may only need a new sign-in: the drawer links to where that is done. */
  relogin: boolean
}

const K = 'schedules.issues'

/** The words (i18n keys under `schedules.issues`) and tone of one finding. An unknown code reads "needs a look". */
export function issueView(issue: ScheduleIssue): IssueView {
  const tone: IssueTone = issue.severity === 'error' ? 'destructive' : 'warning'
  const p = issue.params ?? {}
  const text = (key: string, params: Record<string, string> = {}): IssueText => ({ key: `${K}.${key}`, params })
  const view = (chip: IssueText, field: IssueText): IssueView => ({ chip, field, tone, relogin: issue.code === NEEDS_LOGIN })
  switch (issue.code) {
    case 'schedule_engine_unavailable': {
      const params = { engine: ENGINE_NAME[p.engine] ?? p.engine ?? '' }
      const reason = ENGINE_REASONS.includes(p.reason) ? p.reason : 'cli_missing'
      return view(text(`${issue.code}.chip`, params), text(`${issue.code}.field.${reason}`, params))
    }
    // The pin is an id that no longer resolves: its text never shows it.
    case 'schedule_account_pin_missing':
      return view(text(`${issue.code}.chip`), text(`${issue.code}.field`))
    case NEEDS_LOGIN: {
      const params = { account: p.account ?? '' }
      return view(text(`${issue.code}.chip`, params), text(`${issue.code}.field`, params))
    }
    case 'schedule_model_unlisted': {
      const params = { model: p.model ?? '', replacement: p.replacement ?? '' }
      const suffix = params.replacement ? '' : 'NoReplacement'
      return view(text(`${issue.code}.chip${suffix}`, params), text(`${issue.code}.field${suffix}`, params))
    }
    default:
      return view(text('unknown.chip'), text('unknown.field'))
  }
}

export interface FieldIssues {
  /** The worst tone among them. */
  tone: IssueTone
  items: IssueView[]
}

/** The findings grouped by the field they outline. One on a field this editor does not have stays out (the banner still counts it). */
export function issuesByField(issues: readonly ScheduleIssue[]): Partial<Record<RunWithField, FieldIssues>> {
  const out: Partial<Record<RunWithField, FieldIssues>> = {}
  for (const issue of issues) {
    if (!formKey(issue.field)) continue
    const v = issueView(issue)
    const group = out[issue.field] ?? { tone: v.tone, items: [] }
    out[issue.field] = group
    group.items.push(v)
    if (v.tone === 'destructive') group.tone = 'destructive'
  }
  return out
}

/** How many choices need a look (the banner's N): distinct fields, not findings. */
export function issueFieldCount(issues: readonly ScheduleIssue[]): number {
  return new Set(issues.map((i) => i.field)).size
}

/**
 * The findings still true of the form. Each describes the saved schedule, so it goes once the
 * user changes its field, the engine (the other pins depend on it), or the Project for a field
 * that follows it. Changing the value back shows it again.
 */
export function visibleIssues(issues: readonly ScheduleIssue[] | null | undefined, form: PinForm, saved: PinForm): ScheduleIssue[] {
  if (!issues?.length) return []
  const engineChanged = form.engine !== saved.engine
  const projectChanged = form.project_id !== saved.project_id
  return issues.filter((issue) => {
    const key = formKey(issue.field)
    if (!key) return true
    if (form[key] !== saved[key]) return false
    if (issue.field !== 'engine' && engineChanged) return false
    return !(projectChanged && form[key] === '')
  })
}

/** "✓ Still usable" under a pinned field with no finding, only while some other choice has one (the banner shows). */
export function fieldStillUsable(issues: readonly ScheduleIssue[], field: RunWithField, value: string): boolean {
  return issues.length > 0 && value !== '' && !issues.some((i) => i.field === field)
}

/**
 * The form change of an engine pick. The account and model of the other engine mean nothing
 * there (the backend refuses them), so both go back to following the Project; the effort
 * stays when the new engine takes it. The same engine changes nothing.
 */
export function patchForEngine(form: Pick<ScheduleForm, 'engine' | 'account_id' | 'model' | 'effort'>, engine: 'claude' | 'codex'): Partial<ScheduleForm> {
  if (form.engine === engine) return {}
  return { engine, account_id: '', model: '', effort: pinsForEngine(form, engine).effort ?? form.effort }
}

/**
 * The pins once the engine they are for becomes `engine`, the engine itself left as it is:
 * with none picked the shown engine follows the Project and the settings, and a change there
 * must not keep the other engine's account and model either. Only what changes is returned.
 */
export function pinsForEngine(form: Pick<ScheduleForm, 'account_id' | 'model' | 'effort'>, engine: 'claude' | 'codex'): Partial<ScheduleForm> {
  const out: Partial<ScheduleForm> = {}
  if (form.account_id) out.account_id = ''
  if (form.model) out.model = ''
  if (form.effort && !(effortLevelsFor(engine, null) as readonly string[]).includes(form.effort)) out.effort = ''
  return out
}

/**
 * The radio to show checked: the form's engine, else the effective one. None when the stored
 * engine is not one the app knows (the form holds '' and the engine has a finding), so a click
 * on either radio is a change the user can save.
 */
export function checkedEngine(form: Pick<ScheduleForm, 'engine'>, defaultEngine: 'claude' | 'codex' | null, issues: readonly ScheduleIssue[]): 'claude' | 'codex' | null {
  if (form.engine) return form.engine
  return issues.some((i) => i.field === 'engine') ? null : defaultEngine
}

/**
 * Clears a model pin the list no longer offers once the account, engine or Project it was
 * saved with changed: the backend re-checks it then and refuses it. Kept while they are
 * unchanged (an unchanged save is allowed) and while the list is not known yet.
 */
export function dropGoneModel(form: PinForm, saved: PinForm, offered: readonly string[], ready: boolean): Partial<ScheduleForm> {
  if (!form.model || !ready || offered.includes(form.model)) return {}
  const same = form.account_id === saved.account_id && form.engine === saved.engine && form.project_id === saved.project_id
  return same ? {} : { model: '' }
}

/** A pinned account id the loaded list lacks, also when the list is empty (no account left for that engine). */
export function accountPinMissing(id: string, accounts: readonly { id: string }[], loaded: boolean): boolean {
  return !!id && loaded && !accounts.some((a) => a.id === id)
}

/** A finding's params with its model ids named as the Model select names them. */
export function withModelLabels(params: Record<string, string>, label: (id: string) => string): Record<string, string> {
  const out = { ...params }
  for (const key of ['model', 'replacement']) if (out[key]) out[key] = label(out[key])
  return out
}

/**
 * The banner's second sentence and tone: an error means the next run fails, a warning that it runs
 * but maybe not as chosen. `at` is the next slot's time, null when none is known.
 */
export function bannerDetail(issues: readonly ScheduleIssue[], at: string | null): IssueText & { tone: IssueTone } {
  const error = issues.some((i) => i.severity === 'error')
  const kind = error ? 'error' : 'warning'
  const tone: IssueTone = error ? 'destructive' : 'warning'
  return at ? { key: `${K}.detail.${kind}`, params: { at }, tone } : { key: `${K}.detail.${kind}NoTime`, params: {}, tone }
}
