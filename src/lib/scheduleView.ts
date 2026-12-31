// Schedules screen, list + drawer: the pure rules of the view (groups, "next: in …",
// dirty check, default Project, save / delete flows, route query), tested in
// __tests__/scheduleView.test.mjs. No Vue / i18n imports, so node loads it.

import type { LocationQuery, LocationQueryRaw } from 'vue-router'
import { formatDateTime, formatTime } from './dateFormat.ts'
import {
  CMD_SAVE_SCHEDULE,
  CMD_SET_SCHEDULE_ENABLED,
  formFromSchedule,
  hasTimeLeft,
  inputFromForm,
  pausedByFailures,
  type FormError,
  type Schedule,
  type ScheduleForm,
  type ScheduleInput,
} from './schedules.ts'
import type { Invoke } from './trashKinds.ts'
import { visibleIssues } from './scheduleRunWith.ts'

/** A section of the drawer's form; its root element is `schedule-section-<section>`. */
export type ScheduleSection = 'what' | 'when' | 'runWith' | 'permission'
export type SchedulesTab = 'config' | 'history'
/** `review` = an agent's proposal: saving it is the review, so it saves unchanged too. */
export type DrawerMode = 'create' | 'review' | 'edit'
export type ScheduleGroup = 'attention' | 'on' | 'off'
export type ModeRisk = 'neutral' | 'warning' | 'danger'
export type Engine = 'claude' | 'codex'

type GroupFields = Pick<Schedule, 'project_id' | 'enabled' | 'proposed' | 'paused_reason' | 'timing' | 'last_status'> &
  Partial<Pick<Schedule, 'issues' | 'blocked_by_run_id'>>

/**
 * Waits for the user: a proposal, a pause after failures, a timing that does not parse, or an
 * enabled one whose last run failed, whose pins have issues, or whose slot a still-open session blocks.
 * An off one stays in "Off": the pin checks look at enabled schedules only.
 */
export function needsAttention(s: Omit<GroupFields, 'project_id'>): boolean {
  if (s.proposed || pausedByFailures(s) || s.timing === null) return true
  return s.enabled && (s.last_status === 'error' || (s.issues?.length ?? 0) > 0 || !!s.blocked_by_run_id)
}

const GROUP_ORDER: readonly ScheduleGroup[] = ['attention', 'on', 'off']

/** The list's groups in screen order, empty ones left out; each keeps the backend order. */
export function groupSchedules<T extends GroupFields>(list: readonly T[], projectId: string | null): { key: ScheduleGroup; items: T[] }[] {
  const groups: Record<ScheduleGroup, T[]> = { attention: [], on: [], off: [] }
  for (const s of list) {
    if (projectId && s.project_id !== projectId) continue
    groups[needsAttention(s) ? 'attention' : s.enabled ? 'on' : 'off'].push(s)
  }
  return GROUP_ORDER.filter((key) => groups[key].length > 0).map((key) => ({ key, items: groups[key] }))
}

export interface NextRunIn {
  /** i18n key suffix: `due` has no `n`. */
  key: 'due' | 'minutes' | 'hours' | 'days'
  n: number
  /** `HH:mm` when the slot is today on this machine's clock, else `dd/MM/yyyy HH:mm`. */
  at: string
}

const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

/** "next: in 2 h (09:00)" of an enabled schedule; null when it is off or has no slot. */
export function nextRunIn(nextRunAt: string | null, enabled: boolean, now: number): NextRunIn | null {
  if (!enabled || !nextRunAt) return null
  const slot = new Date(nextRunAt)
  const ms = slot.getTime() - now
  if (Number.isNaN(ms)) return null
  const today = new Date(now)
  const sameDay = slot.getFullYear() === today.getFullYear() && slot.getMonth() === today.getMonth() && slot.getDate() === today.getDate()
  const at = sameDay ? formatTime(slot) : formatDateTime(slot)
  if (ms <= 0) return { key: 'due', n: 0, at }
  const minutes = Math.ceil(ms / MINUTE)
  if (minutes < 60) return { key: 'minutes', n: minutes, at }
  // 59 min 30 s rounds up to 60 min: that reads "in 1 h", never "in 0 h".
  if (ms < DAY) return { key: 'hours', n: Math.max(1, Math.floor(ms / HOUR)), at }
  return { key: 'days', n: Math.floor(ms / DAY), at }
}

/** Switching off is always allowed; switching on needs a reviewed schedule with a slot to come. */
export function canToggle(s: Pick<Schedule, 'enabled' | 'proposed' | 'timing'>, now: number = Date.now()): boolean {
  return s.enabled || (!s.proposed && hasTimeLeft(s, now))
}

/** The two modes that act without asking get a warning / danger tone on the list. */
export function modeRisk(mode: string): ModeRisk {
  if (mode === 'acceptEdits') return 'warning'
  if (mode === 'bypassPermissions') return 'danger'
  return 'neutral'
}

/** Whether the form would save something else than `baseline` (by value, as sent to the backend). */
export function isDirty(form: ScheduleForm, baseline: ScheduleForm): boolean {
  return JSON.stringify(inputFromForm(form)) !== JSON.stringify(inputFromForm(baseline))
}

export function drawerMode(s: Pick<Schedule, 'proposed'> | null): DrawerMode {
  if (!s) return 'create'
  return s.proposed ? 'review' : 'edit'
}

/**
 * Save is on for a valid form; an edit also needs a change. A new schedule or a proposal is
 * saved with its engine pinned, so it also waits for `engine` ({@link engineToSave}) to be known.
 */
export function canSubmit(mode: DrawerMode, invalid: FormError | null, dirty: boolean, busy: boolean, engine: string | null): boolean {
  if (busy || invalid) return false
  return mode === 'edit' ? dirty : engine !== null
}

/**
 * The engine sent on save. A new (or reviewed) schedule pins the effective engine when none
 * is picked; an existing one without an engine keeps none until the user picks one.
 */
export function engineToSave(form: Pick<ScheduleForm, 'engine'>, mode: DrawerMode, defaultEngine: Engine | null): string | null {
  if (mode === 'edit') return form.engine || null
  return form.engine || defaultEngine || null
}

/** What `save_schedule` gets from the drawer. */
export function inputToSave(form: ScheduleForm, mode: DrawerMode, defaultEngine: Engine | null): ScheduleInput {
  return { ...inputFromForm(form), engine: engineToSave(form, mode, defaultEngine) }
}

/** `value` when it names an existing project, else null. */
export function knownProjectId(value: unknown, projects: readonly { id: string }[]): string | null {
  return typeof value === 'string' && projects.some((p) => p.id === value) ? value : null
}

/** The Project of a new schedule: the first candidate naming an existing project, else the first project. */
export function defaultProjectId(candidates: readonly unknown[], projects: readonly { id: string }[]): string {
  for (const c of candidates) {
    const id = knownProjectId(c, projects)
    if (id) return id
  }
  return projects[0]?.id ?? ''
}

/** Saves the drawer's form (`save_schedule` re-checks it) and returns the stored schedule. */
export function saveSchedule({ invoke }: { invoke: Invoke }, input: ScheduleInput): Promise<Schedule> {
  return invoke<Schedule>(CMD_SAVE_SCHEDULE, { input })
}

export type SaveAndEnableResult =
  | { status: 'enabled'; schedule: Schedule }
  | { status: 'saved-not-enabled'; schedule: Schedule; error: unknown }

/**
 * "Save & enable": saves, then switches it on. A failed save throws (nothing was created);
 * a failed switch keeps the saved schedule (no rollback) and says why.
 */
export async function saveAndEnable({ invoke }: { invoke: Invoke }, input: ScheduleInput): Promise<SaveAndEnableResult> {
  const saved = await saveSchedule({ invoke }, input)
  try {
    const schedule = await invoke<Schedule>(CMD_SET_SCHEDULE_ENABLED, { id: saved.id, enabled: true })
    return { status: 'enabled', schedule }
  } catch (error) {
    return { status: 'saved-not-enabled', schedule: saved, error }
  }
}

/** The backend switched it off on save: its new timing has no slot left. */
export function switchedOffBySave(before: Pick<Schedule, 'enabled'>, after: Pick<Schedule, 'enabled'>): boolean {
  return before.enabled && !after.enabled
}

/** The mode after a pick: "do everything" asks once; a cancel keeps the current one. */
export async function pickMode(current: string, next: string, confirmBypass: () => Promise<boolean>): Promise<string> {
  if (next === current || next !== 'bypassPermissions') return next
  return (await confirmBypass()) ? next : current
}

/** Moves it to the Trash; an enabled one asks first. False when the user cancelled. */
export async function deleteWithConfirm(
  { confirm, trash }: { confirm: () => Promise<boolean>; trash: () => Promise<void> },
  s: Pick<Schedule, 'enabled'>,
): Promise<boolean> {
  if (s.enabled && !(await confirm())) return false
  await trash()
  return true
}

/** Skeleton rows only while the first list is on its way; a reload keeps the list. */
export function showSkeleton(loading: boolean, loaded: boolean): boolean {
  return loading && !loaded
}

/** A query key's one string value (the first of a repeated key). */
export function queryValue(query: LocationQuery, key: string): string | null {
  const v = query[key]
  const first = Array.isArray(v) ? v[0] : v
  return typeof first === 'string' && first ? first : null
}

/**
 * The schedule `?id=` opens. Before the list is settled nothing is decided; an id the
 * settled list lacks (deleted, trashed) opens nothing and is dropped from the query.
 */
export function idFromQuery(query: LocationQuery, list: readonly { id: string }[], settled: boolean): { open: string | null; dropId: boolean } {
  const id = queryValue(query, 'id')
  if (!id) return { open: null, dropId: false }
  if (list.some((s) => s.id === id)) return { open: id, dropId: false }
  return { open: null, dropId: settled }
}

/** The current query with `patch` applied; `undefined` removes a key, other screens' keys stay. */
export function withSchedulesQuery(current: LocationQuery, patch: Record<string, string | undefined>): LocationQueryRaw {
  const next: LocationQueryRaw = { ...current }
  for (const [key, value] of Object.entries(patch)) {
    if (value === undefined) delete next[key]
    else next[key] = value
  }
  return next
}

export function tabFromQuery(query: LocationQuery): SchedulesTab {
  return queryValue(query, 'tab') === 'history' ? 'history' : 'config'
}

/** A route change that leaves the open drawer: another `?id=`, or the other tab. */
export function leavesDrawer(to: LocationQuery, from: LocationQuery): boolean {
  return queryValue(to, 'id') !== queryValue(from, 'id') || tabFromQuery(to) !== tabFromQuery(from)
}

/** The Project filter's options: all Projects, then each one by name. */
export function projectFilterOptions(projects: readonly { id: string; name: string }[], all: string): { value: string; label: string }[] {
  return [{ value: '', label: all }, ...projects.map((p) => ({ value: p.id, label: p.name }))]
}

/** The list with `s` put in (replacing the one with its id, else at the end, like a new row in the backend order). */
export function withSchedule<T extends { id: string }>(list: readonly T[], s: T): T[] {
  return list.some((x) => x.id === s.id) ? list.map((x) => (x.id === s.id ? s : x)) : [...list, s]
}

/**
 * The list after a save or a switch: {@link withSchedule} with `s`, whose `issues` and
 * `blocked_by_run_id` only `list_schedules` fills. Until the reload brings them, the listed
 * copy keeps its blocked session and the findings of the fields the save left as they were.
 */
export function withSaved(list: readonly Schedule[], s: Schedule): Schedule[] {
  const old = list.find((x) => x.id === s.id)
  if (!old) return withSchedule(list, s)
  const issues = visibleIssues(old.issues, formFromSchedule(s), formFromSchedule(old))
  return withSchedule(list, { ...s, issues, blocked_by_run_id: old.blocked_by_run_id })
}

/** A tab pick as a query patch: the config tab has no key, and either tab closes the drawer. */
export function tabQuery(tab: SchedulesTab): Record<string, string | undefined> {
  return { tab: tab === 'config' ? undefined : tab, id: undefined }
}

/**
 * A turn ended (`run:unread`, sent for every run at its end) for a run the list shows as a
 * schedule's last one: the list reloads, since nothing else tells it the result changed.
 */
export function endsListedRun(payload: { run_id?: unknown; unread?: unknown } | null | undefined, list: readonly Pick<Schedule, 'last_run_id'>[]): boolean {
  const runId = payload?.run_id
  return payload?.unread === true && typeof runId === 'string' && list.some((s) => s.last_run_id === runId)
}
