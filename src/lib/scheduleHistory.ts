// Schedules › Run history: the filter as the route query holds it, the arguments of
// `list_schedule_firings` (src-tauri/src/schedules/firings.rs), and how a row reads.
// No Vue / i18n imports, so node loads it (__tests__/scheduleHistory.test.mjs).

import type { LocationQuery, LocationQueryRaw } from 'vue-router'
import { backendErrorText } from './backendError.ts'
import { formatDate, formatDateTime, formatTime } from './dateFormat.ts'
import { lastRunChip } from './scheduleLastRun.ts'
import { pageCount } from './sessionList.ts'
import { knownProjectId, queryValue, type Engine } from './scheduleView.ts'
import type { Invoke } from './trashKinds.ts'

export const CMD_LIST_SCHEDULE_FIRINGS = 'list_schedule_firings'

/** The backend's `result` buckets, in the order of the quick cards (after All). */
export const RESULTS = ['done', 'failed', 'running', 'missed', 'skipped'] as const
export const TRIGGERS = ['on_time', 'catch_up', 'manual'] as const
export const ENGINES: readonly Engine[] = ['claude', 'codex']
export const PER_PAGE = [20, 50, 100] as const
const DEFAULT_PER_PAGE = 20
/** The backend refuses a longer search (`MAX_Q_CHARS`). */
export const MAX_SEARCH = 200

export type FiringResult = (typeof RESULTS)[number]
export type Trigger = (typeof TRIGGERS)[number]

export interface FiringRow {
  id: number
  schedule_id: string
  schedule_name: string
  project_id: string
  project_name: string
  slot_at: string
  /** Null for a missed slot. */
  fired_at: string | null
  trigger: string
  status: 'started' | 'skipped' | 'error' | 'missed'
  /** The run fields are null when the run is gone or in the Trash. A skipped row's run is the one still running. */
  run_id: string | null
  run_status: string | null
  run_end_reason: string | null
  /** Whole seconds of a finished run. */
  duration_s: number | null
  engine: string | null
  message_code: string | null
  message: string | null
}

export type FiringCounts = Record<'all' | FiringResult, number>

export interface FiringPage {
  rows: FiringRow[]
  /** Rows matching every filter, `result` included. */
  total: number
  /** Rows per result under every filter but `result`. */
  counts: FiringCounts
}

export interface HistoryFilter {
  schedule: string | null
  /** The screen's Project filter (`?project=`), shared with the list. */
  project: string | null
  result: FiringResult | null
  trigger: Trigger | null
  engine: Engine | null
  /** Local days, `YYYY-MM-DD`, both inclusive. */
  from: string | null
  to: string | null
  q: string
  page: number
  per: number
}

/** The arguments of `list_schedule_firings` (C-2): an absent filter is null, never `""`. */
export interface FiringsArgs {
  schedule_id: string | null
  project_id: string | null
  result: FiringResult | null
  trigger: Trigger | null
  engine: Engine | null
  from: string | null
  to: string | null
  q: string | null
  page: number
  per_page: number
}

function oneOf<T extends string>(value: string | null, allowed: readonly T[]): T | null {
  return allowed.find((a) => a === value) ?? null
}

const YMD = /^(\d{4})-(\d{2})-(\d{2})$/

/** The local midnight of a `YYYY-MM-DD` day; null for anything else (2026-02-30 too). */
function localDay(ymd: string | null, plusDays = 0): Date | null {
  const m = ymd ? YMD.exec(ymd) : null
  if (!m) return null
  const [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])]
  const date = new Date(y, mo - 1, d)
  if (date.getFullYear() !== y || date.getMonth() !== mo - 1 || date.getDate() !== d) return null
  return plusDays ? new Date(y, mo - 1, d + plusDays) : date
}

function positiveInt(value: string | null): number | null {
  if (!value || !/^\d+$/.test(value)) return null
  const n = Number(value)
  return Number.isSafeInteger(n) && n >= 1 ? n : null
}

/** The filter of a route query. Values the backend would refuse are dropped, so a hand-edited URL still lists. */
export function historyFilterFromQuery(query: LocationQuery): HistoryFilter {
  let from = localDay(queryValue(query, 'from')) ? queryValue(query, 'from') : null
  let to = localDay(queryValue(query, 'to')) ? queryValue(query, 'to') : null
  if (from && to && from > to) from = to = null
  const per = positiveInt(queryValue(query, 'per'))
  return {
    schedule: queryValue(query, 'schedule'),
    project: queryValue(query, 'project'),
    result: oneOf(queryValue(query, 'result'), RESULTS),
    trigger: oneOf(queryValue(query, 'trigger'), TRIGGERS),
    engine: oneOf(queryValue(query, 'engine'), ENGINES),
    from,
    to,
    q: (queryValue(query, 'q') ?? '').trim().slice(0, MAX_SEARCH),
    page: positiveInt(queryValue(query, 'page')) ?? 1,
    per: PER_PAGE.find((p) => p === per) ?? DEFAULT_PER_PAGE,
  }
}

/** The query keys of a filter, for `withSchedulesQuery`: a default or empty one is `undefined` (removed). */
export function historyQuery(f: HistoryFilter): Record<string, string | undefined> {
  return {
    schedule: f.schedule ?? undefined,
    project: f.project ?? undefined,
    result: f.result ?? undefined,
    trigger: f.trigger ?? undefined,
    engine: f.engine ?? undefined,
    from: f.from ?? undefined,
    to: f.to ?? undefined,
    q: f.q || undefined,
    page: f.page > 1 ? String(f.page) : undefined,
    per: f.per !== DEFAULT_PER_PAGE ? String(f.per) : undefined,
  }
}

/** The filter with `patch` applied; any change but the page's goes back to page 1. */
export function withFilter(f: HistoryFilter, patch: Partial<HistoryFilter>): HistoryFilter {
  return { ...f, page: 1, ...patch }
}

/**
 * The route that opens the tab on one schedule, e.g. its failed runs ("View errors"), from
 * the screen at `from`: the other filters go, the screen's Project filter stays.
 */
export function historyRoute(from: { query: LocationQuery }, scheduleId: string, result?: FiringResult): { query: LocationQueryRaw } {
  const query: LocationQueryRaw = { tab: 'history', schedule: scheduleId }
  const project = queryValue(from.query, 'project')
  if (project) query.project = project
  if (result) query.result = result
  return { query }
}

/**
 * The filter with a Project the loaded list lacks (deleted, in the Trash) left out, as the
 * header's select does. An empty list may not be loaded yet: the id then stands, so a cold
 * start does not list every Project's runs first.
 */
export function withKnownProject(f: HistoryFilter, projects: readonly { id: string }[]): HistoryFilter {
  if (!f.project || projects.length === 0 || knownProjectId(f.project, projects)) return f
  return { ...f, project: null }
}

/** After the Project filter changed: page 1, and a schedule of another Project (or a gone one) is no longer filtered. */
export function afterProjectChange(f: HistoryFilter, schedules: readonly { id: string; project_id: string }[]): HistoryFilter {
  const inProject = !f.project || schedules.some((s) => s.id === f.schedule && s.project_id === f.project)
  return withFilter(f, { schedule: inProject ? f.schedule : null })
}

/** The date chip: "24/12 – 30/12" when both days are in this year, else full dates; "…" for an open end. */
export function dateRangeText(from: string | null, to: string | null, now: Date = new Date()): string {
  const short = [from, to].every((d) => d?.startsWith(`${now.getFullYear()}-`))
  const text = (d: string | null) => (d ? formatDate(d).slice(0, short ? 5 : undefined) : '…')
  return `${text(from)} – ${text(to)}`
}

export function firingsArgs(f: HistoryFilter): FiringsArgs {
  // `to` is exclusive on the backend: the local midnight after the last day.
  const from = localDay(f.from)
  const to = localDay(f.to, 1)
  const q = f.q.trim().slice(0, MAX_SEARCH)
  return {
    schedule_id: f.schedule,
    project_id: f.project,
    result: f.result,
    trigger: f.trigger,
    engine: f.engine,
    from: from ? from.toISOString() : null,
    to: to ? to.toISOString() : null,
    q: q || null,
    page: f.page,
    per_page: f.per,
  }
}

/** One page of the run history with its counts; the backend checks the arguments again. */
export function listFirings({ invoke }: { invoke: Invoke }, query: FiringsArgs): Promise<FiringPage> {
  return invoke<FiringPage>(CMD_LIST_SCHEDULE_FIRINGS, { query })
}

/** A page past the last one (rows deleted meanwhile, a hand-typed URL) goes to the last. */
export function clampPage(page: number, total: number, per: number): number {
  return Math.min(page, pageCount(total, per))
}

/** "21–40" of a page; `from` is 0 on an empty list. */
export function pageRange(page: number, per: number, total: number): { from: number; to: number } {
  if (total === 0) return { from: 0, to: 0 }
  const from = Math.min((page - 1) * per + 1, total)
  return { from, to: Math.min(page * per, total) }
}

export type ChipKey = 'schedule' | 'project' | 'result' | 'trigger' | 'engine' | 'date' | 'q'

/** The filters in force, in the order of the filter row; the page size is not one. */
export function activeChips(f: HistoryFilter): ChipKey[] {
  const set: Record<ChipKey, boolean> = {
    q: !!f.q,
    schedule: !!f.schedule,
    project: !!f.project,
    result: !!f.result,
    trigger: !!f.trigger,
    engine: !!f.engine,
    date: !!(f.from || f.to),
  }
  return (Object.keys(set) as ChipKey[]).filter((k) => set[k])
}

export function clearChip(f: HistoryFilter, key: ChipKey): HistoryFilter {
  if (key === 'date') return withFilter(f, { from: null, to: null })
  if (key === 'q') return withFilter(f, { q: '' })
  return withFilter(f, { [key]: null })
}

/** No filter left; the page size stays. */
export function clearAll(f: HistoryFilter): HistoryFilter {
  return { schedule: null, project: null, result: null, trigger: null, engine: null, from: null, to: null, q: '', page: 1, per: f.per }
}

/** The Schedule and Project columns say the same on every row once one schedule is picked. */
export function showScheduleColumns(f: HistoryFilter): boolean {
  return !f.schedule
}

/** The bucket of a row, as the backend counts it; null for a started row whose run is gone. */
export function firingResult(row: FiringRow): FiringResult | null {
  if (row.status === 'missed') return 'missed'
  if (row.status === 'skipped') return 'skipped'
  if (row.status === 'error') return 'failed'
  if (row.run_status === 'failed' || row.run_status === 'cancelled') return 'failed'
  if (row.run_status === 'running' || row.run_status === 'fetched') return 'running'
  if (row.run_status === 'done') return 'done'
  return null
}

/** A skipped or missed slot never ran: no time or trigger of its own to show. */
function ran(row: FiringRow): boolean {
  return row.status !== 'skipped' && row.status !== 'missed'
}

/** When it fired: `HH:mm` on the slot's day, else the full date. Null shows "—". */
export function firedAtText(row: FiringRow): string | null {
  if (!ran(row) || !row.fired_at) return null
  const slot = new Date(row.slot_at)
  const fired = new Date(row.fired_at)
  return slot.toDateString() === fired.toDateString() ? formatTime(fired) : formatDateTime(fired)
}

/** i18n key of "How it ran"; null shows "—". */
export function triggerKey(row: FiringRow): string | null {
  const trigger = oneOf(row.trigger, TRIGGERS)
  return ran(row) && trigger ? `schedules.history.triggers.${trigger}` : null
}

/** Whole minutes it fired after its slot, when that is more than one minute; else null. */
export function lateMinutes(row: Pick<FiringRow, 'slot_at' | 'fired_at'>): number | null {
  if (!row.fired_at) return null
  const ms = Date.parse(row.fired_at) - Date.parse(row.slot_at)
  return Number.isFinite(ms) && ms > 60_000 ? Math.floor(ms / 60_000) : null
}

/** "(late 1 h 42)" / "(late 2 h)" / "(late 5 min)" of a row that ran, else null. */
export function lateLabel(row: FiringRow): { key: string; params: { h: number; m: number } } | null {
  const min = ran(row) ? lateMinutes(row) : null
  if (min === null) return null
  const h = Math.floor(min / 60)
  const m = min % 60
  const key = h === 0 ? 'lateMinutes' : m === 0 ? 'lateHours' : 'lateHoursMinutes'
  return { key: `schedules.history.${key}`, params: { h, m } }
}

/** `open`: the Session this row started; `previous`: the one still running that made it skip. */
export function sessionLink(row: FiringRow): 'open' | 'previous' | null {
  if (!row.run_id) return null
  if (row.status === 'started') return 'open'
  if (row.status === 'skipped') return 'previous'
  return null
}

type Translate = (key: string, params?: Record<string, unknown>) => string

/** Why it failed, was skipped or missed, in the UI language; null when the row says nothing. */
export function firingReason(row: Pick<FiringRow, 'message' | 'message_code'>, t: Translate): string | null {
  // A missed row has only its code; `backendErrorText` words `"<code>: "` like a coded error.
  const raw = row.message ?? (row.message_code ? `${row.message_code}: ` : null)
  return raw ? backendErrorText(raw, t) : null
}

export type ResultTone = 'success' | 'running' | 'warning' | 'error' | 'neutral'

export interface ResultLabel {
  tone: ResultTone
  key: string
  params: Record<string, string>
}

function withReason(tone: ResultTone, result: FiringResult, reason: string | null): ResultLabel {
  return reason
    ? { tone, key: `schedules.history.label.${result}`, params: { reason } }
    : { tone, key: `schedules.history.results.${result}`, params: {} }
}

/**
 * The Result cell. A started row reads like the list's last-run chip (`schedules.lastRun.*`,
 * stop reasons included); its run started when the slot fired, so `fired_at` stands in
 * for the run's start, and `now` gives a running one its time so far.
 */
export function resultLabel(row: FiringRow, now: number, t: Translate): ResultLabel {
  if (row.status === 'missed') return withReason('neutral', 'missed', firingReason(row, t))
  if (row.status === 'skipped') return withReason('warning', 'skipped', firingReason(row, t))
  if (row.status === 'error') return withReason('error', 'failed', firingReason(row, t))
  const ended = row.fired_at && row.duration_s !== null ? new Date(Date.parse(row.fired_at) + row.duration_s * 1000).toISOString() : null
  const chip = row.run_id
    ? lastRunChip(
        {
          run_id: row.run_id,
          status: row.run_status === 'fetched' ? 'running' : (row.run_status ?? ''),
          end_reason: row.run_end_reason,
          started_at: row.fired_at,
          ended_at: ended,
          waiting_permission: false,
        },
        { now },
      )
    : null
  if (!chip) return { tone: 'neutral', key: 'schedules.history.label.removed', params: {} }
  return { tone: chip.tone, key: `schedules.lastRun.${chip.key}`, params: chip.params.duration ? { duration: chip.params.duration } : {} }
}
