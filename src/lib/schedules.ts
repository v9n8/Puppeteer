// Schedules screen (`orchestration.schedules`): the shapes of src-tauri/src/schedules
// and the editor form, as pure functions (tested in __tests__/schedules.test.mjs).

import { formatDateTime } from './dateFormat.ts'
import { TRASH_COMMANDS, type Invoke } from './trashKinds.ts'
import type { LastRun } from './scheduleLastRun.ts'

export const CMD_LIST_SCHEDULES = 'list_schedules'
export const CMD_SAVE_SCHEDULE = 'save_schedule'
export const CMD_DELETE_SCHEDULE = 'delete_schedule'
export const CMD_SET_SCHEDULE_ENABLED = 'set_schedule_enabled'
/** Opens one unattended session now; `next_run_at` stays. */
export const CMD_RUN_SCHEDULE_NOW = 'run_schedule_now'
/** `(timing, count 1–10)` → the next slots of a timing not saved yet, RFC 3339 UTC; `[]` when nothing is left. */
export const CMD_PREVIEW_SCHEDULE = 'preview_schedule'
export const EVT_SCHEDULES_CHANGED = 'schedules:changed'
/** Puppeteer MCP tools that write `schedules` straight into the DB (sidecar-mcp/lib/schedule-tools.mjs), with no Tauri event. */
export const SCHEDULE_WRITE_TOOL = /^mcp__puppeteer__schedule_propose$/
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
  /** Proposed by an agent and not reviewed yet: it cannot be switched on. */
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

/** The editor's fields; every timing kind keeps its own value while switching. */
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
  kind: TimingKind
  every_minutes: number
  time: string
  /**
   * Until the editor lists several times and a start time (SH-15): the times after the first
   * and the interval's `anchor` ('' = none), kept as loaded so a save does not drop them.
   */
  extra_times: string[]
  anchor: string
  weekdays: number[]
  once_at: string
}

export type FormError = 'name' | 'prompt' | 'project' | 'every_minutes' | 'time' | 'weekdays' | 'once_at' | 'once_past'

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
    kind: 'daily',
    every_minutes: 60,
    time: '09:00',
    extra_times: [],
    anchor: '',
    weekdays: [1, 2, 3, 4, 5],
    once_at: '',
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
  }
  const t = s.timing
  if (!t) return form
  form.kind = t.kind
  if (t.kind === 'interval') {
    form.every_minutes = t.every_minutes
    form.anchor = t.anchor ?? ''
  }
  if (t.kind === 'daily' || t.kind === 'weekly') {
    const [first, ...rest] = timesOf(t)
    form.time = first ?? form.time
    form.extra_times = rest
  }
  if (t.kind === 'weekly') form.weekdays = [...t.weekdays]
  if (t.kind === 'once') form.once_at = t.at
  return form
}

export function timingFromForm(f: ScheduleForm): Timing {
  switch (f.kind) {
    case 'interval':
      // The editor cannot show a start time yet, so one an interval past a day cannot keep is
      // dropped rather than blocking Save with an error nobody sees.
      return f.anchor && f.every_minutes <= MAX_ANCHORED_MINUTES
        ? { kind: 'interval', every_minutes: f.every_minutes, anchor: f.anchor }
        : { kind: 'interval', every_minutes: f.every_minutes }
    case 'daily':
      return { kind: 'daily', times: formTimes(f) }
    case 'weekly':
      return { kind: 'weekly', weekdays: [...new Set(f.weekdays)].sort((a, b) => a - b), times: formTimes(f) }
    case 'once':
      return { kind: 'once', at: f.once_at }
  }
}

/** The form's times as the backend takes them: ascending, each once (`HH:MM` sorts as text). */
function formTimes(f: ScheduleForm): string[] {
  return [...new Set([f.time, ...f.extra_times])].sort()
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
  if (f.kind === 'interval') {
    const n = f.every_minutes
    if (!Number.isInteger(n) || n < 1 || n > MAX_INTERVAL_MINUTES) return 'every_minutes'
  }
  if ((f.kind === 'daily' || f.kind === 'weekly') && !TIME_RE.test(f.time)) return 'time'
  if (f.kind === 'weekly' && f.weekdays.length === 0) return 'weekdays'
  if (f.kind === 'once' && !ONCE_RE.test(f.once_at)) return 'once_at'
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

/** A timing in words, in the UI language (`schedules.timing.*`). */
export function timingText(timing: Timing | null, t: Translate, locale: string): string {
  const { key, params } = timingSummary(timing)
  const days = Array.isArray(params.days) ? (params.days as number[]).map((d) => dayName(d, locale)).join(', ') : undefined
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
