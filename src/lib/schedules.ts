// Schedules screen (`orchestration.schedules`): the shapes of src-tauri/src/schedules
// and the editor form, as pure functions (tested in __tests__/schedules.test.mjs).

import { formatDateTime } from './dateFormat.ts'
import { TRASH_COMMANDS, type Invoke } from './trashKinds.ts'
import type { LastRun } from './scheduleLastRun.ts'
import { MAX_TIMES, splitMinutes, toMinutes, type EveryUnit } from './scheduleWhen.ts'

export const CMD_LIST_SCHEDULES = 'list_schedules'
export const CMD_SAVE_SCHEDULE = 'save_schedule'
export const CMD_DELETE_SCHEDULE = 'delete_schedule'
export const CMD_SET_SCHEDULE_ENABLED = 'set_schedule_enabled'
/** Opens one unattended session now; `next_run_at` stays. */
export const CMD_RUN_SCHEDULE_NOW = 'run_schedule_now'
/** `(timing, count 1–10)` → the next slots of a timing not saved yet, RFC 3339 UTC; `[]` when nothing is left. */
export const CMD_PREVIEW_SCHEDULE = 'preview_schedule'
/** Switches an agent's proposal on as proposed (backend `schedules::approve`). */
export const CMD_APPROVE_SCHEDULE = 'approve_schedule'
/** After every write, also when an agent's `schedule_propose` succeeds (backend `runs::session_tool_watch`). */
export const EVT_SCHEDULES_CHANGED = 'schedules:changed'
/** A schedule came due but could not start: `{ schedule_id, name, message }` (backend `runner::FAILED_EVENT`). */
export const EVT_SCHEDULE_FAILED = 'schedule:failed'
/** A schedule skipped twice in a row for its still-open last session: `{ schedule_id, project_id, name, run_id }` (backend `blocked::BLOCKED_EVENT`). */
export const EVT_SCHEDULE_BLOCKED = 'schedule:blocked'

export const MAX_INTERVAL_MINUTES = 7 * 24 * 60
/** Same order as `schedules::PERMISSION_MODES`; `plan` is the default. */
export const PERMISSION_MODES = ['plan', 'auto', 'default', 'acceptEdits', 'bypassPermissions'] as const
export const TIMING_KINDS = ['interval', 'daily', 'weekly', 'once'] as const
/** Missed-slot policies, as `schedules::catch_up::POLICIES`; `within_2h` is the default. */
export const CATCH_UP_POLICIES = ['within_2h', 'always', 'skip'] as const

export type CatchUp = (typeof CATCH_UP_POLICIES)[number]

export type TimingKind = (typeof TIMING_KINDS)[number]

/** Wall-clock `HH:MM` times are ascending, each once. `anchor`: the slots are anchor + k·N each day. */
export type Timing =
  | { kind: 'interval'; every_minutes: number; anchor?: string }
  | { kind: 'daily'; times: string[] }
  | { kind: 'weekly'; weekdays: number[]; times: string[] }
  | { kind: 'once'; at: string }

/** Longest interval that may have an `anchor` (backend `timing::MAX_ANCHORED_MINUTES`). */
const MAX_ANCHORED_MINUTES = 24 * 60

export interface Schedule {
  id: string
  project_id: string
  name: string
  prompt: string
  engine: string | null
  permission_mode: string
  /** null: the stored timing does not parse (never due). */
  timing: Timing | null
  enabled: boolean
  /** Proposed by an agent and not reviewed yet: only its card's approval (`approve_schedule`) or a save switches it on. */
  proposed: boolean
  next_run_at: string | null
  last_run_at: string | null
  last_run_id: string | null
  last_status: 'started' | 'skipped' | 'error' | null
  last_message: string | null
  created_at: string
  updated_at: string
  /** Failed tick firings in a row (backend `schedules::pause`). */
  consecutive_failures: number
  /** Why the app switched it off; cleared when it is switched on again. */
  paused_reason: 'repeated_failures' | null
  /** The run of `last_run_id` as it ended; null when none, purged or in the Trash. */
  last_run: LastRun | null
  /** What the loop does with a slot that came due while the app was closed or the machine slept. */
  catch_up: CatchUp
  /** The still-running session that blocked the last slot; null otherwise (filled by `list_schedules`). */
  blocked_by_run_id: string | null
  /** Pins of the run; null = follow the Project. */
  account_id: string | null
  model: string | null
  effort: string | null
  /** What the config health pin checks find on it (filled by `list_schedules`; `[]` from get / save). */
  issues: ScheduleIssue[]
  /** The Session whose agent proposed it. */
  proposed_by_run_id: string | null
  /** That Session's title: '' when it has none, null when it is gone or in the Trash. */
  proposed_by_run_title: string | null
}

/** One finding of a config health pin check on a schedule (backend `schedules::issues`). */
export interface ScheduleIssue {
  code: string
  severity: 'warning' | 'error'
  field: 'engine' | 'account' | 'model' | 'effort'
  params: Record<string, string>
}

export interface ScheduleInput {
  id: string | null
  project_id: string
  name: string
  prompt: string
  engine: string | null
  /** null = follow the Project. */
  account_id: string | null
  model: string | null
  effort: string | null
  permission_mode: string
  timing: Timing
  /** Absent: the default on a new schedule, the stored policy on an update. */
  catch_up?: CatchUp
}

/** The editor's three kinds (`daily` is "pick days" with all seven). */
export const WHEN_KINDS = ['interval', 'weekly', 'once'] as const
export type WhenKind = (typeof WHEN_KINDS)[number]

const ALL_DAYS = [0, 1, 2, 3, 4, 5, 6]

/** The editor's fields; every kind keeps its own values while switching. */
export interface ScheduleForm {
  id: string | null
  project_id: string
  name: string
  prompt: string
  /** '' = none picked: the save pins the Project's effective engine (backend `ScheduleInput.engine`). */
  engine: '' | 'claude' | 'codex'
  /** '' = follow the Project. */
  account_id: string
  model: string
  effort: string
  permission_mode: string
  kind: WhenKind
  /** "Every N minutes / hours", saved as `every_minutes`. */
  every_n: number
  every_unit: EveryUnit
  /** The interval's start time, `HH:MM`; '' = none (a row saved before start times). */
  anchor: string
  weekdays: number[]
  /** As typed, maybe unsorted or twice; saved ascending, each once. */
  times: string[]
  once_at: string
  catch_up: CatchUp
}

export type FormError = 'name' | 'prompt' | 'project' | 'every_minutes' | 'anchor' | 'time' | 'weekdays' | 'once_at' | 'once_past'

const TIME_RE = /^([01]\d|2[0-3]):[0-5]\d$/
const ONCE_RE = /^\d{4}-\d{2}-\d{2}T([01]\d|2[0-3]):[0-5]\d$/

export function emptyForm(projectId: string): ScheduleForm {
  return {
    id: null,
    project_id: projectId,
    name: '',
    prompt: '',
    engine: '',
    account_id: '',
    model: '',
    effort: '',
    permission_mode: 'plan',
    kind: 'weekly',
    every_n: 1,
    every_unit: 'hours',
    // A new interval counts from a time of day, so its slots do not drift.
    anchor: '09:00',
    weekdays: [...ALL_DAYS],
    times: ['09:00'],
    once_at: '',
    catch_up: 'within_2h',
  }
}

/** A daily / weekly timing's times; a row stored before `times` holds one `time`. */
function timesOf(t: { times?: readonly string[]; time?: string }): string[] {
  if (t.times) return [...t.times]
  return t.time ? [t.time] : []
}

export function formFromSchedule(s: Schedule): ScheduleForm {
  const form: ScheduleForm = {
    ...emptyForm(s.project_id),
    id: s.id,
    name: s.name,
    prompt: s.prompt,
    engine: s.engine === 'claude' || s.engine === 'codex' ? s.engine : '',
    account_id: s.account_id ?? '',
    model: s.model ?? '',
    effort: s.effort ?? '',
    permission_mode: s.permission_mode,
    catch_up: s.catch_up,
  }
  const t = s.timing
  if (!t) return form
  if (t.kind === 'interval') {
    const { n, unit } = splitMinutes(t.every_minutes)
    return { ...form, kind: 'interval', every_n: n, every_unit: unit, anchor: t.anchor ?? '' }
  }
  if (t.kind === 'once') return { ...form, kind: 'once', once_at: t.at }
  const times = timesOf(t)
  return {
    ...form,
    kind: 'weekly',
    weekdays: t.kind === 'daily' ? [...ALL_DAYS] : [...t.weekdays],
    times: times.length > 0 ? times : form.times,
  }
}

export function timingFromForm(f: ScheduleForm): Timing {
  switch (f.kind) {
    case 'interval': {
      const every_minutes = toMinutes(f.every_n, f.every_unit)
      return f.anchor ? { kind: 'interval', every_minutes, anchor: f.anchor } : { kind: 'interval', every_minutes }
    }
    case 'weekly': {
      const weekdays = [...new Set(f.weekdays)].sort((a, b) => a - b)
      return weekdays.length === ALL_DAYS.length ? { kind: 'daily', times: formTimes(f) } : { kind: 'weekly', weekdays, times: formTimes(f) }
    }
    case 'once':
      return { kind: 'once', at: f.once_at }
  }
}

/** The form's times as the backend takes them: ascending, each once (`HH:MM` sorts as text). */
function formTimes(f: ScheduleForm): string[] {
  return [...new Set(f.times)].sort()
}

/**
 * The first field the backend would refuse (same rules as `schedules::validate`), or null.
 * A one-time slot at or before `now` is refused here too: the backend saves it but
 * can never switch it on.
 */
export function formError(f: ScheduleForm, now: number = Date.now()): FormError | null {
  if (!f.project_id) return 'project'
  const name = f.name.trim()
  if (!name || name.length > 200) return 'name'
  if (!f.prompt.trim()) return 'prompt'
  return whenError(f, now)
}

/** The first "When it runs" field the backend would refuse (`schedules::timing::validate`), or null. */
export function whenError(f: ScheduleForm, now: number = Date.now()): FormError | null {
  if (f.kind === 'interval') {
    const n = f.every_n
    if (!Number.isInteger(n) || n < 1 || toMinutes(n, f.every_unit) > MAX_INTERVAL_MINUTES) return 'every_minutes'
    if (f.anchor && (!TIME_RE.test(f.anchor) || toMinutes(n, f.every_unit) > MAX_ANCHORED_MINUTES)) return 'anchor'
  }
  if (f.kind === 'weekly') {
    if (f.times.length === 0 || !f.times.every((x) => TIME_RE.test(x)) || new Set(f.times).size > MAX_TIMES) return 'time'
    if (f.weekdays.length === 0) return 'weekdays'
  }
  if (f.kind === 'once' && (!ONCE_RE.test(f.once_at) || !isRealDay(f.once_at))) return 'once_at'
  if (f.kind === 'once' && onceAtMs(f.once_at) <= now) return 'once_past'
  return null
}

/** The field an error belongs to: "in the past" is the date field's. */
export function errorField(error: FormError): FormError {
  return error === 'once_past' ? 'once_at' : error
}

/**
 * The error the form shows: only once the user touched its field (left it, or changed it),
 * so a new form does not open with Name already in red.
 */
export function shownFormError(error: FormError | null, touched: ReadonlySet<FormError>): FormError | null {
  if (!error) return null
  return touched.has(errorField(error)) ? error : null
}

/**
 * Fields counted as touched when a saved schedule opens: only the one its stored values
 * already fail (a one-time slot that has passed), so that error shows at once while a
 * field that appears later (Repeat switched) waits like in a new form.
 */
export function touchedAtOpen(f: ScheduleForm, now: number = Date.now()): Set<FormError> {
  const error = formError(f, now)
  return new Set(error ? [errorField(error)] : [])
}

/** Its `YYYY-MM-DD` names a real day: a typed `2027-02-29` does not (JS would roll it to 1 March). */
function isRealDay(at: string): boolean {
  const [y, m, d] = at.slice(0, 10).split('-').map(Number)
  const day = new Date(y, m - 1, d)
  return day.getFullYear() === y && day.getMonth() === m - 1 && day.getDate() === d
}

/** `YYYY-MM-DDTHH:MM` on this machine's clock, as epoch ms (the backend reads it as local time too). */
function onceAtMs(at: string): number {
  const [date, time] = at.split('T')
  const [y, m, d] = date.split('-').map(Number)
  const [hh, mm] = time.split(':').map(Number)
  return new Date(y, m - 1, d, hh, mm).getTime()
}

export function inputFromForm(f: ScheduleForm): ScheduleInput {
  return {
    id: f.id,
    project_id: f.project_id,
    name: f.name.trim(),
    prompt: f.prompt.trim(),
    engine: f.engine || null,
    account_id: f.account_id.trim() || null,
    model: f.model.trim() || null,
    effort: f.effort.trim() || null,
    permission_mode: f.permission_mode,
    timing: timingFromForm(f),
    catch_up: f.catch_up,
  }
}

/** What `run_schedule_now` returns (backend `runner::RunNowOutcome`). */
export interface RunNowOutcome {
  status: 'started' | 'still_running'
  run_id: string
}

/** Whether it has a slot to come: not for a `once` that has passed (the backend refuses to switch that on). */
export function hasTimeLeft(s: Pick<Schedule, 'timing'>, now: number = Date.now()): boolean {
  if (!s.timing) return false
  return s.timing.kind !== 'once' || onceAtMs(s.timing.at) > now
}

/** "Run now" needs a reviewed schedule (a proposal is not saved yet). */
export function canRunNow(s: Pick<Schedule, 'proposed'>): boolean {
  return !s.proposed
}

/** The app switched it off after it failed to start several times in a row. */
export function pausedByFailures(s: Pick<Schedule, 'enabled' | 'paused_reason'>): boolean {
  return !s.enabled && s.paused_reason === 'repeated_failures'
}

/** Where a schedule notification's click goes: the Schedules screen, at `scheduleId` when the click names one. */
export function schedulesRoute(scheduleId?: string | null): { name: 'schedules'; query?: { id: string } } {
  return scheduleId ? { name: 'schedules', query: { id: scheduleId } } : { name: 'schedules' }
}

/** The toast after "Run now": its variant and the i18n key (under `schedules.runNow`). */
export function runNowToast(o: RunNowOutcome): { variant: 'success' | 'error'; key: 'started' | 'stillRunning' } {
  return o.status === 'started' ? { variant: 'success', key: 'started' } : { variant: 'error', key: 'stillRunning' }
}

/** What {@link trashSchedule} needs, passed in so it runs without Tauri. */
export interface TrashScheduleDeps {
  invoke: Invoke
  movedToTrash: (name: string, undo: () => Promise<unknown>) => unknown
}

/** Moves a schedule to the Trash (no confirm: the toast's Undo restores it). */
export async function trashSchedule({ invoke, movedToTrash }: TrashScheduleDeps, s: Pick<Schedule, 'id' | 'name'>): Promise<void> {
  await invoke(CMD_DELETE_SCHEDULE, { id: s.id })
  movedToTrash(s.name, () => invoke(TRASH_COMMANDS.restore, { kind: 'schedule', id: s.id }))
}

/** Toggle a day (0 = Sunday) in a weekday list, kept sorted. */
export function toggleWeekday(days: readonly number[], day: number): number[] {
  return days.includes(day) ? days.filter((d) => d !== day) : [...days, day].sort((a, b) => a - b)
}

/**
 * The i18n key (under `schedules.timing`) and params describing a timing.
 * Weekday params are day numbers; the view turns them into names.
 */
export function timingSummary(t: Timing | null): { key: string; params: Record<string, unknown> } {
  if (!t) return { key: 'invalid', params: {} }
  switch (t.kind) {
    case 'interval': {
      const hours = t.every_minutes % 60 === 0
      const n = hours ? t.every_minutes / 60 : t.every_minutes
      if (t.anchor) return { key: hours ? 'everyHoursFrom' : 'everyMinutesFrom', params: { n, from: t.anchor } }
      return { key: hours ? 'everyHours' : 'everyMinutes', params: { n } }
    }
    case 'daily':
      return { key: 'daily', params: { time: timesOf(t).join(', ') } }
    case 'weekly':
      return { key: 'weekly', params: { time: timesOf(t).join(', '), days: t.weekdays } }
    case 'once':
      return { key: 'once', params: { at: formatDateTime(t.at) || t.at } }
  }
}

type Translate = (key: string, params?: Record<string, unknown>) => string

/** A short weekday name in `locale` (0 = Sunday). */
export function dayName(day: number, locale: string): string {
  // 2026-11-08 is a Sunday: day 0.
  return new Date(2026, 10, 8 + day).toLocaleDateString(locale, { weekday: 'short' })
}

/**
 * Weekdays in words, Monday first: three days or more in a row read as a range
 * ("Mon–Fri", vi "Thứ 2–6"), others one by one ("Sat, Sun").
 */
export function dayList(days: readonly number[], locale: string): string {
  const order = [...new Set(days)].sort((a, b) => ((a + 6) % 7) - ((b + 6) % 7))
  const parts: string[] = []
  for (let i = 0; i < order.length; ) {
    let j = i
    while (j + 1 < order.length && (order[j + 1] + 6) % 7 === ((order[j] + 6) % 7) + 1) j++
    if (j - i >= 2) parts.push(dayRange(dayName(order[i], locale), dayName(order[j], locale)))
    else for (let k = i; k <= j; k++) parts.push(dayName(order[k], locale))
    i = j + 1
  }
  return parts.join(', ')
}

/** "Mon–Fri"; names sharing a first word say it once ("Thứ 2" … "Thứ 6" → "Thứ 2–6"). */
function dayRange(first: string, last: string): string {
  const prefix = first.slice(0, first.lastIndexOf(' ') + 1)
  return prefix && last.startsWith(prefix) ? `${first}–${last.slice(prefix.length)}` : `${first}–${last}`
}

/** A timing in words, in the UI language (`schedules.timing.*`). */
export function timingText(timing: Timing | null, t: Translate, locale: string): string {
  const { key, params } = timingSummary(timing)
  const days = Array.isArray(params.days) ? dayList(params.days as number[], locale) : undefined
  return t(`schedules.timing.${key}`, { ...params, days })
}

/** A trashed schedule's `detail` (its timing as JSON, `trash_kinds::schedule`) in words, or `null` when it does not parse. */
export function trashTimingText(detail: string | null, t: Translate, locale: string): string | null {
  if (!detail) return null
  let timing: unknown
  try {
    timing = JSON.parse(detail)
  } catch {
    // The backend sends only a timing that parses; anything else shows no detail.
    return null
  }
  const kind = (timing as { kind?: unknown } | null)?.kind
  return TIMING_KINDS.includes(kind as TimingKind) ? timingText(timing as Timing, t, locale) : null
}
