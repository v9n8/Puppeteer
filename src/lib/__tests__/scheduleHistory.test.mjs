// Unit tests for lib/scheduleHistory.ts (Schedules › Run history).
// Run: node --test src/lib/__tests__/scheduleHistory.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  activeChips,
  afterProjectChange,
  clampPage,
  clearAll,
  clearChip,
  dateRangeText,
  firedAtText,
  firingReason,
  firingResult,
  firingsArgs,
  historyFilterFromQuery,
  historyQuery,
  historyRoute,
  lateLabel,
  lateMinutes,
  listFirings,
  pageRange,
  resultLabel,
  RESULTS,
  sessionLink,
  showScheduleColumns,
  triggerKey,
  withFilter,
  withKnownProject,
} from '../scheduleHistory.ts'
import { withSchedulesQuery } from '../scheduleView.ts'

const t = (key, params) => (params && Object.keys(params).length ? `${key}${JSON.stringify(params)}` : key)
const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

const SLOT = '2026-12-29T08:30:00Z'
const row = (patch = {}) => ({
  id: 1,
  schedule_id: 's1',
  schedule_name: 'Standup',
  project_id: 'p1',
  project_name: 'Shop',
  slot_at: SLOT,
  fired_at: SLOT,
  trigger: 'on_time',
  status: 'started',
  run_id: 'r1',
  run_status: 'done',
  run_end_reason: null,
  duration_s: 360,
  engine: 'claude',
  message_code: null,
  message: null,
  ...patch,
})
const gone = { run_id: null, run_status: null, run_end_reason: null, duration_s: null }
const later = (ms) => new Date(Date.parse(SLOT) + ms).toISOString()

test('firingResult follows the backend buckets', () => {
  assert.equal(firingResult(row()), 'done')
  assert.equal(firingResult(row({ run_status: 'running' })), 'running')
  assert.equal(firingResult(row({ run_status: 'fetched' })), 'running')
  assert.equal(firingResult(row({ run_status: 'failed' })), 'failed')
  assert.equal(firingResult(row({ run_status: 'cancelled' })), 'failed')
  assert.equal(firingResult(row({ status: 'error', ...gone })), 'failed')
  assert.equal(firingResult(row({ status: 'skipped', run_status: 'running' })), 'skipped')
  assert.equal(firingResult(row({ status: 'missed', fired_at: null, ...gone })), 'missed')
  assert.equal(firingResult(row(gone)), null, 'a started row whose run is gone is in no bucket')
  // The quick cards and the select send only what the backend takes.
  assert.deepEqual([...RESULTS].sort(), ['done', 'failed', 'missed', 'running', 'skipped'])
})

test('resultLabel: a started row reads like the list chip, with its duration', () => {
  assert.deepEqual(resultLabel(row(), 0, t), { tone: 'success', key: 'schedules.lastRun.doneFor', params: { duration: '6m 00s' } })
  assert.deepEqual(resultLabel(row({ duration_s: null }), 0, t), { tone: 'success', key: 'schedules.lastRun.done', params: {} })
  const running = row({ run_status: 'running', duration_s: null })
  assert.deepEqual(resultLabel(running, Date.parse(SLOT) + 4 * 60_000, t).params, { duration: '4m 00s' })
  assert.deepEqual(resultLabel(running, Date.parse(SLOT) + 5 * 60_000, t).params, { duration: '5m 00s' }, 'time so far follows now')
  assert.equal(resultLabel(row({ run_status: 'fetched', duration_s: null }), Date.parse(SLOT), t).key, 'schedules.lastRun.runningFor')
  assert.equal(resultLabel(row({ run_status: 'failed', run_end_reason: 'unattended_time' }), 0, t).key, 'schedules.lastRun.stoppedTimeLimit')
  assert.equal(resultLabel(row({ run_status: 'cancelled', run_end_reason: 'app_closed' }), 0, t).key, 'schedules.lastRun.stoppedAppClosed')
  assert.equal(resultLabel(row({ run_status: 'cancelled', run_end_reason: 'quota' }), 0, t).key, 'schedules.lastRun.stoppedQuota')
  assert.equal(resultLabel(row({ run_status: 'failed' }), 0, t).tone, 'error')
  assert.deepEqual(resultLabel(row(gone), 0, t), { tone: 'neutral', key: 'schedules.history.label.removed', params: {} })
})

test('resultLabel: failed, skipped and missed rows say why, through the coded-error map', () => {
  const failed = resultLabel(row({ status: 'error', ...gone, message: "project_folder_missing: folder '/x' is missing" }), 0, t)
  assert.deepEqual(failed, { tone: 'error', key: 'schedules.history.label.failed', params: { reason: 'errors.projectFolderMissing{"path":"/x"}' } })
  const skipped = resultLabel(row({ status: 'skipped', message: 'schedule_last_running: the last session is still running' }), 0, t)
  assert.deepEqual(skipped, { tone: 'warning', key: 'schedules.history.label.skipped', params: { reason: 'errors.scheduleLastRunning' } })
  // A missed row stores only its code (`message` NULL).
  const missed = resultLabel(row({ status: 'missed', fired_at: null, ...gone, message_code: 'schedule_missed_too_late' }), 0, t)
  assert.deepEqual(missed, { tone: 'neutral', key: 'schedules.history.label.missed', params: { reason: 'errors.scheduleMissedTooLate' } })
  for (const code of ['schedule_missed_skip', 'schedule_missed_caught_up', 'schedule_missed_in_trash', 'schedule_missed_feature_off']) {
    assert.match(firingReason({ message: null, message_code: code }, t), /^errors\.scheduleMissed/, code)
  }
  // Nothing to say: the plain result name.
  assert.deepEqual(resultLabel(row({ status: 'error', ...gone }), 0, t), { tone: 'error', key: 'schedules.history.results.failed', params: {} })
  // An uncoded engine error is shown as it came.
  assert.equal(firingReason({ message: 'spawn failed', message_code: null }, t), 'spawn failed')
})

test('every result key the table renders exists in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const s = JSON.parse(read(`../../i18n/locales/${lang}/schedules.json`))
    for (const r of RESULTS) assert.equal(typeof s.history.results[r], 'string', `${lang} results.${r}`)
    for (const k of ['failed', 'skipped', 'missed']) assert.match(s.history.label[k], /\{reason\}/, `${lang} label.${k}`)
    assert.equal(typeof s.history.label.removed, 'string')
    for (const k of ['on_time', 'catch_up', 'manual']) assert.equal(typeof s.history.triggers[k], 'string', `${lang} triggers.${k}`)
  }
})

test('lateMinutes and lateLabel: more than one minute after the slot', () => {
  assert.equal(lateMinutes(row({ fired_at: later(60_000) })), null)
  assert.equal(lateMinutes(row({ fired_at: later(61_000) })), 1)
  assert.equal(lateMinutes(row({ fired_at: later(-5 * 60_000) })), null, 'a clock that went back is not late')
  assert.equal(lateMinutes(row({ fired_at: null })), null)
  assert.deepEqual(lateLabel(row({ fired_at: later(102 * 60_000) })), { key: 'schedules.history.lateHoursMinutes', params: { h: 1, m: 42 } })
  assert.equal(lateLabel(row({ fired_at: later(120 * 60_000) })).key, 'schedules.history.lateHours')
  assert.equal(lateLabel(row({ fired_at: later(5 * 60_000) })).key, 'schedules.history.lateMinutes')
  assert.equal(lateLabel(row({ status: 'skipped', fired_at: later(10 * 60_000) })), null, 'a skipped slot shows "—", not a delay')
})

test('skipped and missed rows show "—" for when and how they ran', () => {
  assert.equal(firedAtText(row({ status: 'skipped' })), null)
  assert.equal(firedAtText(row({ status: 'missed', fired_at: null })), null)
  assert.equal(triggerKey(row({ status: 'skipped' })), null)
  assert.equal(triggerKey(row({ status: 'missed' })), null)
  assert.equal(triggerKey(row({ trigger: 'catch_up' })), 'schedules.history.triggers.catch_up')
  assert.equal(triggerKey(row({ status: 'error', trigger: 'manual', ...gone })), 'schedules.history.triggers.manual')
  assert.equal(triggerKey(row({ trigger: 'other' })), null)
  // Same local day as the slot: the time only; another day: the date too.
  const at = (h, d = 29) => new Date(2026, 11, d, h, 5).toISOString()
  assert.equal(firedAtText(row({ slot_at: at(8), fired_at: at(10) })), '10:05')
  assert.equal(firedAtText(row({ slot_at: at(8), fired_at: at(9, 30) })), '30/12/2026 09:05')
})

test('sessionLink: the started Session, the one a skip waited for, or none', () => {
  assert.equal(sessionLink(row()), 'open')
  assert.equal(sessionLink(row({ status: 'skipped', run_id: 'r0' })), 'previous')
  assert.equal(sessionLink(row({ status: 'skipped', run_id: null })), null)
  assert.equal(sessionLink(row({ status: 'error', ...gone })), null)
  assert.equal(sessionLink(row({ status: 'missed', fired_at: null, ...gone })), null)
  assert.equal(sessionLink(row(gone)), null, 'a removed run has no link')
})

const FULL = {
  schedule: 's1',
  project: 'p1',
  result: 'failed',
  trigger: 'catch_up',
  engine: 'codex',
  from: '2026-12-24',
  to: '2026-12-30',
  q: 'standup',
  page: 3,
  per: 50,
}

test('query ↔ filter round-trips; defaults stay out of the URL', () => {
  const query = Object.fromEntries(Object.entries(historyQuery(FULL)).filter(([, v]) => v !== undefined))
  assert.deepEqual(query, { schedule: 's1', project: 'p1', result: 'failed', trigger: 'catch_up', engine: 'codex', from: '2026-12-24', to: '2026-12-30', q: 'standup', page: '3', per: '50' })
  assert.deepEqual(historyFilterFromQuery(query), FULL)
  const empty = historyFilterFromQuery({})
  assert.deepEqual(empty, { schedule: null, project: null, result: null, trigger: null, engine: null, from: null, to: null, q: '', page: 1, per: 20 })
  assert.ok(Object.values(historyQuery(empty)).every((v) => v === undefined))
})

test('bad query values are dropped, never sent', () => {
  const f = historyFilterFromQuery({ result: 'x', trigger: 'x', engine: 'x', per: '7', page: '0', from: '2026-13-01', to: '2026-02-30' })
  assert.deepEqual([f.result, f.trigger, f.engine, f.per, f.page, f.from, f.to], [null, null, null, 20, 1, null, null])
  assert.equal(historyFilterFromQuery({ page: 'abc' }).page, 1)
  assert.equal(historyFilterFromQuery({ page: '-2' }).page, 1)
  assert.equal(historyFilterFromQuery({ per: '100000' }).per, 20)
  const reversed = historyFilterFromQuery({ from: '2026-12-30', to: '2026-12-24' })
  assert.deepEqual([reversed.from, reversed.to], [null, null])
  assert.deepEqual([historyFilterFromQuery({ from: '2026-12-24' }).from, historyFilterFromQuery({ to: '2026-12-24' }).to], ['2026-12-24', '2026-12-24'])
  // vue-router gives a repeated key as an array: its first value counts.
  const arrays = historyFilterFromQuery({ result: ['failed', 'done'], schedule: ['a', 'b'] })
  assert.deepEqual([arrays.result, arrays.schedule], ['failed', 'a'])
  assert.equal(historyFilterFromQuery({ q: `  ${'x'.repeat(5000)}` }).q.length, 200)
})

test('withSchedulesQuery + historyQuery keep other keys and drop cleared ones', () => {
  const current = { tab: 'history', id: 'keep', result: 'failed', page: '4' }
  const next = withSchedulesQuery(current, historyQuery(withFilter(historyFilterFromQuery(current), { result: null })))
  assert.deepEqual(next, { tab: 'history', id: 'keep' })
})

test('withFilter goes back to page 1 on any change but the page', () => {
  assert.equal(withFilter(FULL, { engine: 'claude' }).page, 1)
  assert.equal(withFilter(FULL, { per: 100 }).page, 1)
  assert.equal(withFilter(FULL, { page: 7 }).page, 7)
})

test('firingsArgs: C-2 names, local-day bounds with an exclusive end, null for no filter', () => {
  const args = firingsArgs({ ...FULL, q: '  stand  ' })
  assert.deepEqual(args, {
    schedule_id: 's1',
    project_id: 'p1',
    result: 'failed',
    trigger: 'catch_up',
    engine: 'codex',
    from: new Date(2026, 11, 24).toISOString(),
    to: new Date(2026, 11, 31).toISOString(),
    q: 'stand',
    page: 3,
    per_page: 50,
  })
  const none = firingsArgs(historyFilterFromQuery({}))
  assert.deepEqual(none, { schedule_id: null, project_id: null, result: null, trigger: null, engine: null, from: null, to: null, q: null, page: 1, per_page: 20 })
  // One day: from its midnight to the next one, across a month end and a year end.
  const day = firingsArgs({ ...FULL, from: '2026-12-31', to: '2026-12-31' })
  assert.deepEqual([day.from, day.to], [new Date(2026, 11, 31).toISOString(), new Date(2027, 0, 1).toISOString()])
  // A DST change day (EU 2026-03-29) still ends at the next local midnight.
  const dst = firingsArgs({ ...FULL, from: '2026-03-29', to: '2026-03-29' })
  assert.equal(dst.to, new Date(2026, 2, 30).toISOString())
})

test('listFirings sends the arguments as `query`', async () => {
  const calls = []
  const invoke = async (cmd, args) => {
    calls.push([cmd, args])
    return { rows: [], total: 0, counts: { all: 0, done: 0, failed: 0, running: 0, missed: 0, skipped: 0 } }
  }
  const args = firingsArgs(historyFilterFromQuery({ schedule: 's1' }))
  await listFirings({ invoke }, args)
  assert.deepEqual(calls, [['list_schedule_firings', { query: args }]])
})

test('activeChips, clearChip and clearAll', () => {
  assert.deepEqual(activeChips(historyFilterFromQuery({ per: '50', page: '2' })), [])
  assert.deepEqual(activeChips(FULL), ['q', 'schedule', 'project', 'result', 'trigger', 'engine', 'date'])
  assert.deepEqual(activeChips({ ...FULL, from: null, q: '', project: null }), ['schedule', 'result', 'trigger', 'engine', 'date'])
  const noDate = clearChip(FULL, 'date')
  assert.deepEqual([noDate.from, noDate.to, noDate.page], [null, null, 1])
  assert.equal(clearChip(FULL, 'q').q, '')
  assert.equal(clearChip(FULL, 'schedule').schedule, null)
  assert.deepEqual(clearAll(FULL), { ...historyFilterFromQuery({}), per: 50 })
})

test('the Schedule and Project columns hide once one schedule is filtered', () => {
  assert.equal(showScheduleColumns(FULL), false)
  assert.equal(showScheduleColumns({ ...FULL, schedule: null }), true)
})

test('historyRoute keeps the screen\'s Project filter and drops the rest', () => {
  assert.deepEqual(historyRoute({ query: { id: 's1' } }, 's1'), { query: { tab: 'history', schedule: 's1' } })
  const from = { query: { id: 's1', project: 'p1', result: 'done', page: '3' } }
  assert.deepEqual(historyRoute(from, 's1', 'failed'), { query: { tab: 'history', schedule: 's1', project: 'p1', result: 'failed' } })
})

test('an unknown Project is not sent once the Projects list is loaded', () => {
  const f = { ...FULL, project: 'gone' }
  assert.equal(withKnownProject(f, [{ id: 'p1' }]).project, null)
  assert.equal(withKnownProject(f, []).project, 'gone', 'not loaded yet: it stands, no flash of every Project')
  assert.equal(withKnownProject(FULL, [{ id: 'p1' }]), FULL)
})

test('a Project change goes to page 1 and drops a schedule of another Project', () => {
  const schedules = [{ id: 's1', project_id: 'p1' }, { id: 's2', project_id: 'p2' }]
  const toP2 = afterProjectChange({ ...FULL, project: 'p2' }, schedules)
  assert.deepEqual([toP2.schedule, toP2.page, toP2.result], [null, 1, 'failed'])
  const same = afterProjectChange({ ...FULL, schedule: 's2', project: 'p2' }, schedules)
  assert.deepEqual([same.schedule, same.page], ['s2', 1])
  assert.equal(afterProjectChange({ ...FULL, project: null }, schedules).schedule, 's1', 'All Projects keeps it')
  assert.equal(afterProjectChange({ ...FULL, schedule: 'trashed' }, schedules).schedule, null)
})

test('dateRangeText: short days in this year, full dates otherwise', () => {
  const now = new Date(2026, 11, 31)
  assert.equal(dateRangeText('2026-12-24', '2026-12-30', now), '24/12 – 30/12')
  assert.equal(dateRangeText('2025-12-24', '2026-01-02', now), '24/12/2025 – 02/01/2026')
  assert.equal(dateRangeText('2026-12-24', null, now), '24/12/2026 – …')
  assert.equal(dateRangeText(null, '2026-12-30', now), '… – 30/12/2026')
})

test('clampPage and pageRange', () => {
  assert.equal(clampPage(999999, 45, 20), 3)
  assert.equal(clampPage(2, 0, 20), 1)
  assert.equal(clampPage(2, 45, 20), 2)
  assert.deepEqual(pageRange(1, 20, 5), { from: 1, to: 5 })
  assert.deepEqual(pageRange(2, 20, 45), { from: 21, to: 40 })
  assert.deepEqual(pageRange(1, 20, 0), { from: 0, to: 0 })
})

test('the tab, table and buttons keep their wiring', () => {
  const tab = read('../../components/schedules/ScheduleHistoryTab.vue')
  const table = read('../../components/schedules/ScheduleHistoryTable.vue')
  const view = read('../../views/SchedulesView.vue')
  assert.match(tab, /:aria-pressed=/, 'quick cards say which one is on')
  assert.match(tab, /schedules\.history\.removeFilter/, 'a chip names what it removes')
  assert.match(tab, /enterUnlessIme\(/, 'Enter in the search applies at once, not mid-IME')
  assert.match(tab, /mine !== ticket/, 'a slow answer does not overwrite a newer filter')
  assert.match(tab, /schedules\.history\.keepNote/)
  assert.match(tab, /listen\(EVT_SCHEDULES_CHANGED/)
  assert.match(table, /v-if="columns"[^>]*>\{\{ t\('schedules\.history\.col\.schedule'\)/, 'header hides with the column')
  assert.match(table, /<td v-if="columns"/, 'cells hide with the column')
  assert.match(view, /router\.push\(historyRoute\(route, \$event\)\)/, 'the drawer button opens the tab on its schedule')
  assert.match(view, /router\.push\(historyRoute\(route, \$event, 'failed'\)\)/, '"View errors" opens its failed runs')
  assert.match(tab, /page\.value = null\n\s*loadError\.value =/, 'a failed load shows no rows of the last filter')
  assert.match(tab, /watch\(\(\) => filter\.value\.project, \(\) => setFilter\(afterProjectChange\(/, 'a header Project change goes through the filter')
})
