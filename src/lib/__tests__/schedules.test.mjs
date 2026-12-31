// Unit tests for lib/schedules.ts (the Schedules screen's editor form).
// Run: node --test src/lib/__tests__/schedules.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  PERMISSION_MODES,
  SCHEDULE_WRITE_TOOL,
  canRunNow,
  hasTimeLeft,
  pausedByFailures,
  runNowToast,
  schedulesRoute,
  emptyForm,
  formError,
  formFromSchedule,
  shownFormError,
  touchedAtOpen,
  inputFromForm,
  dayList,
  whenError,
  timingFromForm,
  timingSummary,
  timingText,
  toggleWeekday,
  trashSchedule,
  trashTimingText,
} from '../schedules.ts'

const filled = (patch = {}) => ({ ...emptyForm('p1'), name: ' Morning PRs ', prompt: ' Review PRs ', ...patch })

const schedule = (timing, patch = {}) => ({
  id: 's1',
  project_id: 'p1',
  name: 'n',
  prompt: 'p',
  engine: 'codex',
  permission_mode: 'acceptEdits',
  timing,
  enabled: true,
  proposed: false,
  next_run_at: null,
  last_run_at: null,
  last_run_id: null,
  last_status: null,
  last_message: null,
  created_at: 'c',
  updated_at: 'u',
  catch_up: 'within_2h',
  ...patch,
})

test('a new form is an every-day 09:00 plan-mode schedule on the default engine', () => {
  const f = emptyForm('p1')
  assert.equal(f.kind, 'weekly', 'the "pick days" row, all seven ticked')
  assert.deepEqual(f.weekdays, [0, 1, 2, 3, 4, 5, 6])
  assert.deepEqual(timingFromForm(f), { kind: 'daily', times: ['09:00'] })
  assert.equal(f.permission_mode, 'plan')
  assert.equal(f.catch_up, 'within_2h')
  assert.equal(inputFromForm(filled()).engine, null)
  // A new interval counts from a time of day (no drift).
  assert.deepEqual(timingFromForm({ ...f, kind: 'interval' }), { kind: 'interval', every_minutes: 60, anchor: '09:00' })
})

test('the input carries the timing of the chosen kind only, in the Rust shape', () => {
  assert.deepEqual(inputFromForm(filled({ kind: 'interval', every_n: 30, every_unit: 'minutes', anchor: '', catch_up: 'skip' })), {
    id: null,
    project_id: 'p1',
    name: 'Morning PRs',
    prompt: 'Review PRs',
    engine: null,
    account_id: null,
    model: null,
    effort: null,
    permission_mode: 'plan',
    timing: { kind: 'interval', every_minutes: 30 },
    catch_up: 'skip',
  })
  assert.deepEqual(timingFromForm(filled({ kind: 'interval', every_n: 4, every_unit: 'hours', anchor: '08:00' })), {
    kind: 'interval',
    every_minutes: 240,
    anchor: '08:00',
  })
  assert.deepEqual(timingFromForm(filled({ kind: 'weekly', weekdays: [5, 1, 5], times: ['07:30'] })), {
    kind: 'weekly',
    weekdays: [1, 5],
    times: ['07:30'],
  })
  assert.deepEqual(timingFromForm(filled({ kind: 'once', once_at: '2026-11-09T07:15' })), { kind: 'once', at: '2026-11-09T07:15' })
})

test('a stored schedule round-trips through the form', () => {
  for (const timing of [
    { kind: 'interval', every_minutes: 45 },
    { kind: 'interval', every_minutes: 61 },
    { kind: 'interval', every_minutes: 240, anchor: '08:00' },
    { kind: 'interval', every_minutes: 1440, anchor: '00:30' },
    { kind: 'interval', every_minutes: 10080 },
    { kind: 'daily', times: ['08:30'] },
    { kind: 'daily', times: ['08:30', '12:00', '17:00'] },
    { kind: 'weekly', weekdays: [0, 6], times: ['10:00'] },
    { kind: 'weekly', weekdays: [1, 2, 3, 4, 5], times: ['08:30', '17:00'] },
    { kind: 'weekly', weekdays: [1, 3], times: ['07:00', '12:00', '18:30'] },
    { kind: 'once', at: '2026-12-01T06:00' },
  ]) {
    const f = formFromSchedule(schedule(timing, { catch_up: 'always' }))
    assert.deepEqual(inputFromForm(f), {
      id: 's1',
      project_id: 'p1',
      name: 'n',
      prompt: 'p',
      engine: 'codex',
      account_id: null,
      model: null,
      effort: null,
      permission_mode: 'acceptEdits',
      timing,
      catch_up: 'always',
    })
  }
  // An unreadable timing opens on the default one.
  assert.deepEqual(timingFromForm(formFromSchedule(schedule(null))), { kind: 'daily', times: ['09:00'] })
})

test('the account, model and effort pins go through the form; blank follows the Project', () => {
  const f = emptyForm('p1')
  assert.deepEqual([f.account_id, f.model, f.effort], ['', '', ''])
  const pinned = schedule({ kind: 'daily', times: ['08:30'] }, { account_id: 'acc-1', model: 'gpt-5', effort: 'high' })
  const form = formFromSchedule(pinned)
  assert.deepEqual([form.account_id, form.model, form.effort], ['acc-1', 'gpt-5', 'high'])
  // Saving a pinned schedule keeps its pins (an edit of another field must not clear them).
  const input = inputFromForm({ ...form, name: 'renamed' })
  assert.deepEqual([input.account_id, input.model, input.effort], ['acc-1', 'gpt-5', 'high'])
  const following = formFromSchedule(schedule({ kind: 'daily', times: ['08:30'] }, { account_id: null, model: null, effort: null }))
  assert.deepEqual([following.account_id, following.model, following.effort], ['', '', ''])
  const blank = inputFromForm({ ...form, account_id: '', model: '  ', effort: '' })
  assert.deepEqual([blank.account_id, blank.model, blank.effort], [null, null, null])
  assert.equal(inputFromForm({ ...form, model: ' gpt-5 ' }).model, 'gpt-5')
})

test('an interval opens in hours when it is whole hours, else in minutes', () => {
  const open = (every_minutes, anchor) => formFromSchedule(schedule({ kind: 'interval', every_minutes, anchor }))
  const pick = (f) => [f.kind, f.every_n, f.every_unit, f.anchor]
  assert.deepEqual(pick(open(240, '08:00')), ['interval', 4, 'hours', '08:00'])
  assert.deepEqual(pick(open(90)), ['interval', 90, 'minutes', ''], 'an interval saved before start times has none')
  assert.deepEqual(pick(open(61)), ['interval', 61, 'minutes', ''])
  assert.deepEqual(pick(open(1440)), ['interval', 24, 'hours', ''])
  assert.deepEqual(pick(open(10080)), ['interval', 168, 'hours', ''])
  // Without a start time it saves without one: the old behaviour stays.
  assert.equal('anchor' in timingFromForm(open(90)), false)
})

test('every day and the old one-time shapes open on the "pick days" row', () => {
  const daily = formFromSchedule(schedule({ kind: 'daily', times: ['08:30', '17:00'] }))
  assert.equal(daily.kind, 'weekly')
  assert.deepEqual(daily.weekdays, [0, 1, 2, 3, 4, 5, 6])
  assert.deepEqual(daily.times, ['08:30', '17:00'])
  // Rows stored before several times (Trash sends the stored JSON as it is) open on their one time.
  const oldDaily = formFromSchedule(schedule({ kind: 'daily', time: '07:00' }))
  assert.deepEqual([oldDaily.weekdays.length, oldDaily.times], [7, ['07:00']])
  const oldWeekly = formFromSchedule(schedule({ kind: 'weekly', weekdays: [1], time: '07:15' }))
  assert.deepEqual(oldWeekly.times, ['07:15'])
  assert.deepEqual(timingFromForm(oldWeekly), { kind: 'weekly', weekdays: [1], times: ['07:15'] })
  // A weekly row with all seven days (saved by an older client) saves as daily.
  const seven = formFromSchedule(schedule({ kind: 'weekly', weekdays: [0, 1, 2, 3, 4, 5, 6], times: ['09:00'] }))
  assert.deepEqual(timingFromForm(seven), { kind: 'daily', times: ['09:00'] })
})

test('all seven days save as daily, in any order and with repeats; six stay weekly', () => {
  const week = (weekdays) => timingFromForm(filled({ kind: 'weekly', weekdays, times: ['08:30'] }))
  assert.deepEqual(week([6, 5, 4, 3, 2, 1, 0]), { kind: 'daily', times: ['08:30'] })
  assert.deepEqual(week([1, 1, 2, 3, 4, 5, 6, 0, 0]), { kind: 'daily', times: ['08:30'] })
  assert.deepEqual(week([1, 2, 3, 4, 5, 6]), { kind: 'weekly', weekdays: [1, 2, 3, 4, 5, 6], times: ['08:30'] })
  // Unticking one day of a daily schedule makes it weekly.
  const daily = formFromSchedule(schedule({ kind: 'daily', times: ['08:30'] }))
  assert.deepEqual(timingFromForm({ ...daily, weekdays: toggleWeekday(daily.weekdays, 0) }), {
    kind: 'weekly',
    weekdays: [1, 2, 3, 4, 5, 6],
    times: ['08:30'],
  })
})

test('the times save ascending and each once, as typed in any order', () => {
  const times = (list) => timingFromForm(filled({ kind: 'weekly', weekdays: [1], times: list })).times
  assert.deepEqual(times(['17:00', '08:30', '17:00']), ['08:30', '17:00'])
  assert.deepEqual(times(['23:59', '00:00']), ['00:00', '23:59'])
  // Twelve different times are the most; a thirteenth repeated one still fits.
  const twelve = Array.from({ length: 12 }, (_, h) => `${String(h).padStart(2, '0')}:00`)
  assert.equal(whenError(filled({ kind: 'weekly', times: twelve })), null)
  assert.equal(whenError(filled({ kind: 'weekly', times: [...twelve, '00:00'] })), null)
  assert.equal(whenError(filled({ kind: 'weekly', times: [...twelve, '12:00'] })), 'time')
})

test('formError names the first field the backend would refuse', () => {
  assert.equal(formError(filled()), null)
  const cases = [
    [{ project_id: '' }, 'project'],
    [{ name: '   ' }, 'name'],
    [{ name: 'x'.repeat(201) }, 'name'],
    [{ prompt: '' }, 'prompt'],
    [{ kind: 'interval', every_n: 0 }, 'every_minutes'],
    [{ kind: 'interval', every_n: -1 }, 'every_minutes'],
    [{ kind: 'interval', every_n: 1.5 }, 'every_minutes'],
    [{ kind: 'interval', every_n: NaN }, 'every_minutes'],
    [{ kind: 'interval', every_n: 169, every_unit: 'hours' }, 'every_minutes'],
    [{ kind: 'interval', every_n: 7 * 24 * 60 + 1, every_unit: 'minutes', anchor: '' }, 'every_minutes'],
    [{ kind: 'interval', every_n: 168, every_unit: 'hours' }, 'anchor'],
    [{ kind: 'interval', every_n: 25, every_unit: 'hours', anchor: '09:00' }, 'anchor'],
    [{ kind: 'interval', every_n: 2, every_unit: 'hours', anchor: '8:00' }, 'anchor'],
    [{ kind: 'weekly', times: ['8:30'] }, 'time'],
    [{ kind: 'weekly', times: ['08:30', '24:00'] }, 'time'],
    [{ kind: 'weekly', times: ['12:60'] }, 'time'],
    [{ kind: 'weekly', times: ['08:30', ''] }, 'time'],
    [{ kind: 'weekly', times: [] }, 'time'],
    [{ kind: 'weekly', weekdays: [] }, 'weekdays'],
    [{ kind: 'once', once_at: '' }, 'once_at'],
    [{ kind: 'once', once_at: '2026-11-09T' }, 'once_at'],
    [{ kind: 'once', once_at: 'T07:15' }, 'once_at'],
    [{ kind: 'once', once_at: '2026-11-09T07:15:00' }, 'once_at'],
    // A day that does not exist (typed by hand), which JS would roll over to the next month.
    [{ kind: 'once', once_at: '2099-02-29T09:00' }, 'once_at'],
    [{ kind: 'once', once_at: '2099-04-31T09:00' }, 'once_at'],
    [{ kind: 'once', once_at: '2099-13-01T09:00' }, 'once_at'],
    [{ kind: 'once', once_at: '2099-00-10T09:00' }, 'once_at'],
    [{ kind: 'once', once_at: '2099-01-00T09:00' }, 'once_at'],
  ]
  for (const [patch, want] of cases) assert.equal(formError(filled(patch)), want, JSON.stringify(patch))
  // Within the limits, and no start time: fine.
  for (const ok of [
    { kind: 'interval', every_n: 1, every_unit: 'minutes' },
    { kind: 'interval', every_n: 24, every_unit: 'hours' },
    { kind: 'interval', every_n: 168, every_unit: 'hours', anchor: '' },
    { kind: 'interval', every_n: 10080, every_unit: 'minutes', anchor: '' },
    { kind: 'once', once_at: '2096-02-29T09:00' },
    { kind: 'once', once_at: '2099-12-31T23:59' },
  ]) {
    assert.equal(formError(filled(ok)), null, JSON.stringify(ok))
  }
  // Fields of another kind do not count.
  assert.equal(formError(filled({ kind: 'interval', times: ['bad'], weekdays: [], once_at: '' })), null)
  // The name / prompt checks come first; whenError is the timing part alone.
  assert.equal(formError(filled({ name: '', kind: 'interval', every_n: 0 })), 'name')
  assert.equal(whenError(filled({ name: '', kind: 'interval', every_n: 0 })), 'every_minutes')
})

test('formError refuses a one-time slot that is not ahead of now', () => {
  const now = new Date(2026, 10, 9, 7, 15).getTime() // 2026-11-09 07:15 on this machine's clock
  const once = (at) => formError(filled({ kind: 'once', once_at: at }), now)
  assert.equal(once('2026-11-09T07:14'), 'once_past')
  assert.equal(once('2026-11-09T07:15'), 'once_past')
  assert.equal(once('2026-11-09T07:16'), null)
  assert.equal(once('2027-01-01T00:00'), null)
  // A badly formed value is still reported as such, not as "past".
  assert.equal(once('2026-11-09'), 'once_at')
  // The default clock is the real one: a slot years ahead passes.
  assert.equal(formError(filled({ kind: 'once', once_at: '2099-01-01T00:00' })), null)
})

test('a new schedule form opens with no field in red: an error waits until its field is touched', () => {
  const error = formError(emptyForm('p1'))
  assert.equal(error, 'name', 'the form is still invalid')
  assert.equal(shownFormError(error, new Set()), null, 'nothing red on open')
  assert.equal(shownFormError(error, new Set(['prompt'])), null, 'another field touched')
  assert.equal(shownFormError(error, new Set(['name'])), 'name')
  // "In the past" belongs to the date field.
  assert.equal(shownFormError('once_past', new Set(['once_at'])), 'once_past')
  assert.equal(shownFormError(null, new Set(['name'])), null)
})

test('the Schedules editor shows an error only once its field is touched, and resets on open', () => {
  const read = (f) => readFileSync(new URL(`../../components/schedules/${f}`, import.meta.url), 'utf8')
  const drawer = read('ScheduleDrawer.vue')
  assert.match(drawer, /shownFormError\(invalidField\.value, touched\.value\)/)
  for (const section of ['ScheduleWhatSection.vue', 'ScheduleWhenSection.vue']) {
    assert.match(read(section), /return props\.shownError === field \? t\(/, `${section}: fieldError reads the shown error, not the raw one`)
  }
  // Run now says why it is locked in its title (Button shows it on hover while disabled) and keeps its name.
  assert.match(
    read('ScheduleRow.vue'),
    /<Button\s+variant="ghost"\s+size="icon-sm"\s+:disabled="!canRunNow\(schedule\) \|\| running"\s+:title="runNowTitle"\s+:aria-label="t\('schedules\.runNow\.title'\)"/,
  )
  const reset = drawer.match(/function reset\([^)]*\) \{[\s\S]*?\n\}/)?.[0] ?? ''
  assert.match(reset, /touched\.value = s \? touchedAtOpen\(f\) : new Set\(\)/, 'a new form starts untouched, a saved one from its stored error only')
  assert.doesNotMatch(drawer, /form\.value\?\.id \? invalidField/, 'no edit-mode bypass')
  // Save stays disabled while invalid and says why in its title (Button shows it on hover while disabled).
  const saves = drawer.match(/<Button\b[^>]*:disabled="!canSave"[^>]*>/g) ?? []
  assert.equal(saves.length, 3, 'Save & enable, Save only, Save changes')
  for (const b of saves) assert.match(b, /:title="invalidField \? t\(`schedules\.formError\.\$\{invalidField\}`\) : undefined"/, b)
  assert.doesNotMatch(drawer, /<span class="inline-flex" :title=/, 'no hand-made title wrapper: Button has its own')
})

test('a saved schedule shows only the error its stored values have on open', () => {
  const daily = formFromSchedule(schedule({ kind: 'daily', times: ['09:00'] }))
  const touched = touchedAtOpen(daily)
  assert.equal(touched.size, 0, 'a valid schedule opens with nothing touched')
  // Switch Repeat to Once: the new, empty date field waits until it is touched.
  const once = { ...daily, kind: 'once', once_at: '' }
  assert.equal(formError(once), 'once_at')
  assert.equal(shownFormError(formError(once), touched), null)
  assert.equal(shownFormError(formError(once), new Set(['once_at'])), 'once_at')
  // A one-time slot that has passed is red at once, under the date field.
  const passed = formFromSchedule(schedule({ kind: 'once', at: '2020-01-01T09:00' }))
  assert.deepEqual([...touchedAtOpen(passed)], ['once_at'])
  assert.equal(shownFormError(formError(passed), touchedAtOpen(passed)), 'once_past')
})

test('canRunNow needs a saved schedule, on or off', () => {
  assert.equal(canRunNow(schedule(null, { enabled: false })), true)
  assert.equal(canRunNow(schedule(null)), true)
  assert.equal(canRunNow(schedule(null, { proposed: true })), false)
})

test('pausedByFailures: only a schedule the app switched off after failing in a row', () => {
  assert.equal(pausedByFailures(schedule(null, { enabled: false, paused_reason: 'repeated_failures' })), true)
  assert.equal(pausedByFailures(schedule(null, { enabled: false, paused_reason: null })), false)
  // Switched back on: the label goes even before the row reloads with the reason cleared.
  assert.equal(pausedByFailures(schedule(null, { enabled: true, paused_reason: 'repeated_failures' })), false)
})

test('runNowToast tells a started session from one that is still running', () => {
  assert.deepEqual(runNowToast({ status: 'started', run_id: 'r' }), { variant: 'success', key: 'started' })
  assert.deepEqual(runNowToast({ status: 'still_running', run_id: 'r' }), { variant: 'error', key: 'stillRunning' })
})

test('toggleWeekday adds in order and removes', () => {
  assert.deepEqual(toggleWeekday([1, 5], 3), [1, 3, 5])
  assert.deepEqual(toggleWeekday([1, 3, 5], 3), [1, 5])
  assert.deepEqual(toggleWeekday([], 0), [0])
})

test('timingSummary picks a key per kind', () => {
  assert.deepEqual(timingSummary({ kind: 'interval', every_minutes: 120 }), { key: 'everyHours', params: { n: 2 } })
  assert.deepEqual(timingSummary({ kind: 'interval', every_minutes: 90 }), { key: 'everyMinutes', params: { n: 90 } })
  assert.deepEqual(timingSummary({ kind: 'daily', times: ['08:30'] }), { key: 'daily', params: { time: '08:30' } })
  assert.deepEqual(timingSummary({ kind: 'weekly', weekdays: [1, 3], times: ['08:30'] }), {
    key: 'weekly',
    params: { time: '08:30', days: [1, 3] },
  })
  // Several times a day, in one list.
  assert.deepEqual(timingSummary({ kind: 'daily', times: ['08:30', '17:00'] }), { key: 'daily', params: { time: '08:30, 17:00' } })
  assert.deepEqual(timingSummary({ kind: 'weekly', weekdays: [1, 2, 3, 4, 5], times: ['08:30', '17:00'] }), {
    key: 'weekly',
    params: { time: '08:30, 17:00', days: [1, 2, 3, 4, 5] },
  })
  const twelve = Array.from({ length: 12 }, (_, h) => `${String(h * 2).padStart(2, '0')}:00`)
  assert.equal(timingSummary({ kind: 'daily', times: twelve }).params.time, twelve.join(', '))
  // From a fixed time of day.
  assert.deepEqual(timingSummary({ kind: 'interval', every_minutes: 240, anchor: '08:00' }), {
    key: 'everyHoursFrom',
    params: { n: 4, from: '08:00' },
  })
  assert.deepEqual(timingSummary({ kind: 'interval', every_minutes: 90, anchor: '08:00' }), {
    key: 'everyMinutesFrom',
    params: { n: 90, from: '08:00' },
  })
  assert.deepEqual(timingSummary({ kind: 'interval', every_minutes: 420, anchor: '08:00' }), {
    key: 'everyHoursFrom',
    params: { n: 7, from: '08:00' },
  })
  // A stored row from before several times (the Trash shows the stored JSON).
  assert.deepEqual(timingSummary({ kind: 'daily', time: '08:30' }), { key: 'daily', params: { time: '08:30' } })
  assert.deepEqual(timingSummary({ kind: 'weekly', weekdays: [1], time: '08:30' }), { key: 'weekly', params: { time: '08:30', days: [1] } })
  assert.deepEqual(timingSummary({ kind: 'once', at: '2026-11-09T07:15' }), { key: 'once', params: { at: '09/11/2026 07:15' } })
  assert.deepEqual(timingSummary(null), { key: 'invalid', params: {} })
})

test('every timing summary has its words in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/schedules.json`, import.meta.url), 'utf8'))
    for (const key of ['everyMinutes', 'everyHours', 'everyMinutesFrom', 'everyHoursFrom', 'daily', 'weekly', 'once', 'invalid']) {
      assert.ok(msgs.timing[key]?.trim(), `${lang}: timing.${key}`)
    }
    assert.match(msgs.timing.everyHoursFrom, /\{n\}.*\{from\}/, `${lang}: everyHoursFrom names N and the start`)
    assert.match(msgs.timing.everyMinutesFrom, /\{n\}.*\{from\}/, `${lang}: everyMinutesFrom names N and the start`)
  }
})

test('every schedule mode, Auto included, has a label and a hint in en and vi', () => {
  assert.ok(PERMISSION_MODES.includes('auto'))
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/schedules.json`, import.meta.url), 'utf8'))
    for (const mode of PERMISSION_MODES) {
      assert.ok(msgs.mode[mode]?.trim(), `${lang}: ${mode} label`)
      assert.ok(msgs.modeHint[mode]?.trim(), `${lang}: ${mode} hint`)
    }
  }
})

// An agent's schedule_propose writes the DB with no Tauri event: the open Schedules
// screen must still refresh once the tool's result comes back.
test('SCHEDULE_WRITE_TOOL matches the puppeteer schedule write tool only', () => {
  assert.ok(SCHEDULE_WRITE_TOOL.test('mcp__puppeteer__schedule_propose'))
  for (const name of ['mcp__puppeteer__schedules_list', 'mcp__puppeteer__session_read', 'mcp__other__schedule_propose', 'schedule_propose']) {
    assert.ok(!SCHEDULE_WRITE_TOOL.test(name), name)
  }
})

test('liveRuns emits schedules:changed after a schedule write tool result', () => {
  const live = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8')
  assert.match(live, /callsPuppeteerTool\(p, SCHEDULE_WRITE_TOOL\)\) schedulesDirty = true/)
  assert.match(
    live,
    /schedulesDirty && \(p\?\.type === 'user' \|\| p\?\.type === 'result'\)\) \{\n\s+schedulesDirty = false\n\s+emit\(EVT_SCHEDULES_CHANGED\)/,
  )
  const view = readFileSync(new URL('../../views/SchedulesView.vue', import.meta.url), 'utf8')
  assert.match(view, /listen\(EVT_SCHEDULES_CHANGED, \(\) => void load\(\)\)/)
  assert.match(view, /listen\(EVT_TRASH_CHANGED, \(\) => void load\(\)\)/, 'a restore from the Trash shows up')
})

test('trashSchedule moves it to the Trash without asking, and Undo restores it', async () => {
  const calls = []
  const invoke = async (cmd, args) => {
    calls.push([cmd, args])
  }
  let shown
  await trashSchedule({ invoke, movedToTrash: (name, undo) => (shown = { name, undo }) }, { id: 's1', name: 'Morning PRs' })
  assert.deepEqual(calls, [['delete_schedule', { id: 's1' }]])
  assert.equal(shown.name, 'Morning PRs')
  await shown.undo()
  assert.deepEqual(calls[1], ['restore_item', { kind: 'schedule', id: 's1' }])
  // Only an enabled schedule asks first (deleteWithConfirm, scheduleView.test.mjs); the drawer goes through it.
  const drawer = readFileSync(new URL('../../components/schedules/ScheduleDrawer.vue', import.meta.url), 'utf8')
  assert.match(drawer, /deleteWithConfirm\(/)
  assert.match(drawer, /trashSchedule\(\{ invoke, movedToTrash \}, s\)/)
})

test('trashSchedule shows no toast when the delete fails', async () => {
  let shown = false
  const invoke = async () => {
    throw new Error('Feature off')
  }
  await assert.rejects(trashSchedule({ invoke, movedToTrash: () => (shown = true) }, { id: 's1', name: 'n' }), /Feature off/)
  assert.equal(shown, false)
})

test('the empty Schedules list offers New, or Projects when there is no project', () => {
  const view = readFileSync(new URL('../../views/SchedulesView.vue', import.meta.url), 'utf8')
  const list = readFileSync(new URL('../../components/schedules/ScheduleList.vue', import.meta.url), 'utf8')
  const empty = list.match(/<EmptyState[\s\S]*?<\/EmptyState>/)?.[0] ?? ''
  assert.match(empty, /:hint="t\(noProjects \? 'schedules\.needProject' : 'schedules\.emptyHint'\)"/)
  assert.match(empty, /@click="emit\('create'\)"/)
  assert.match(empty, /@click="router\.push\('\/projects'\)"/)
  assert.match(empty, /t\('schedules\.openProjects'\)/)
  assert.match(
    view,
    /<Button id="schedules-new" size="xs" :disabled="noProjects" :title="noProjects \? t\('schedules\.needProject'\) : undefined" @click="openNew">/,
    'the disabled New says why in its title (Button shows it on hover while disabled)',
  )
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/schedules.json`, import.meta.url), 'utf8'))
    for (const k of ['emptyHint', 'needProject', 'openProjects']) assert.ok(msgs[k]?.trim(), `${lang} schedules.${k}`)
  }
})

const t = (key, params) => (params ? `${key} ${JSON.stringify(params)}` : key)
const locales = (lang, ns) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/${ns}.json`, import.meta.url), 'utf8'))

test('hasTimeLeft: a one-time schedule whose time has passed has none, as the backend says', () => {
  const now = new Date(2026, 10, 9, 7, 15).getTime() // 2026-11-09 07:15 on this machine's clock
  assert.equal(hasTimeLeft(schedule({ kind: 'once', at: '2026-11-09T07:14' }), now), false)
  assert.equal(hasTimeLeft(schedule({ kind: 'once', at: '2026-11-09T07:15' }), now), false)
  assert.equal(hasTimeLeft(schedule({ kind: 'once', at: '2026-11-09T07:16' }), now), true)
  assert.equal(hasTimeLeft(schedule({ kind: 'daily', time: '07:00' }), now), true)
  assert.equal(hasTimeLeft(schedule({ kind: 'interval', every_minutes: 30 }), now), true)
  assert.equal(hasTimeLeft(schedule(null), now), false, 'an unreadable timing never comes due')
})

test('the switch locks a passed one-time schedule and its name says why', () => {
  const actions = readFileSync(new URL('../../components/schedules/useScheduleActions.ts', import.meta.url), 'utf8')
  const row = readFileSync(new URL('../../components/schedules/ScheduleRow.vue', import.meta.url), 'utf8')
  // canToggle (scheduleView.test.mjs) guards both the switch and the write.
  assert.match(actions, /if \(!canToggle\(s\) \|\| toggling\.value\.has\(s\.id\)\) return/)
  assert.match(row, /:disabled="!canToggle\(schedule\)"/)
  assert.match(row, /:label="toggleLabel"/)
  const label = row.match(/const toggleLabel = computed\([\s\S]*?\n\}\)/)?.[0] ?? ''
  assert.match(label, /t\('errors\.scheduleNoTimeLeft'\)/)
  assert.match(label, /t\(s\.enabled \? 'schedules\.toggle\.off' : 'schedules\.toggle\.on'\)/)
})

test('timingText words each kind, with day names in the UI locale', () => {
  assert.equal(timingText({ kind: 'interval', every_minutes: 120 }, t, 'en'), 'schedules.timing.everyHours {"n":2}')
  assert.equal(timingText({ kind: 'daily', time: '08:30' }, t, 'en'), 'schedules.timing.daily {"time":"08:30"}')
  assert.equal(timingText({ kind: 'weekly', weekdays: [1, 3], time: '07:00' }, t, 'en'), 'schedules.timing.weekly {"time":"07:00","days":"Mon, Wed"}')
  assert.equal(
    timingText({ kind: 'weekly', weekdays: [1, 2, 3, 4, 5], times: ['08:30', '17:00'] }, t, 'en'),
    'schedules.timing.weekly {"time":"08:30, 17:00","days":"Mon–Fri"}',
  )
  assert.equal(timingText(null, t, 'en'), 'schedules.timing.invalid {}')
})

test('dayList: three days or more in a row read as a range, Monday first and Sunday last', () => {
  assert.equal(dayList([1, 2, 3, 4, 5], 'en'), 'Mon–Fri')
  assert.equal(dayList([5, 4, 3, 2, 1, 1], 'en'), 'Mon–Fri', 'any order, repeats once')
  assert.equal(dayList([1, 3, 5], 'en'), 'Mon, Wed, Fri')
  assert.equal(dayList([6, 0], 'en'), 'Sat, Sun')
  assert.equal(dayList([5, 6, 0], 'en'), 'Fri–Sun')
  assert.equal(dayList([0, 1], 'en'), 'Mon, Sun', 'the week does not wrap from Sunday to Monday')
  assert.equal(dayList([1, 2, 4, 5, 6], 'en'), 'Mon, Tue, Thu–Sat')
  assert.equal(dayList([1], 'en'), 'Mon')
  assert.equal(dayList([], 'en'), '')
  // Vietnamese names share their first word: it is said once ("Thứ 2–6"); Sunday ("CN") does not share it.
  assert.equal(dayList([1, 2, 3, 4, 5], 'vi'), 'Thứ 2–6')
  assert.equal(dayList([5, 6, 0], 'vi'), 'Thứ 6–CN')
  assert.equal(dayList([1, 3], 'vi'), 'Thứ 2, Thứ 4')
})

test('a trashed schedule shows its timing in the UI language, nothing when it does not parse', () => {
  const detail = JSON.stringify({ kind: 'weekly', weekdays: [1, 3], time: '07:00' })
  assert.equal(trashTimingText(detail, t, 'en'), 'schedules.timing.weekly {"time":"07:00","days":"Mon, Wed"}')
  for (const bad of [null, '', 'Weekly Mon 07:00', '{"kind":"cron"}', 'null', '42']) assert.equal(trashTimingText(bad, t, 'en'), null, String(bad))
  const list = readFileSync(new URL('../../components/trash/TrashItemList.vue', import.meta.url), 'utf8')
  assert.match(list, /item\.kind === 'schedule' \? trashTimingText\(item\.detail, t, locale\.value\) : item\.detail/)
})

test('the Trash and the account dialog call schedules "Lịch chạy" in Vietnamese', () => {
  const trash = locales('vi', 'trash')
  assert.equal(trash.tab.schedules, 'Lịch chạy')
  for (const ns of ['trash', 'accountImpact']) {
    assert.doesNotMatch(JSON.stringify(locales('vi', ns)), /lịch hẹn/i, ns)
  }
})

test('the schedule wording: switch, Run now, the five modes and Repeat, in en and vi', () => {
  const want = {
    vi: { on: 'Bật lịch', off: 'Tắt lịch', runNow: 'Chạy thử ngay (lịch hẹn vẫn giữ nguyên)', weekly: 'Chọn thứ trong tuần' },
    en: { on: 'Switch the schedule on', off: 'Switch the schedule off', runNow: 'Test run now (the schedule stays as it is)', weekly: 'Pick days of the week' },
  }
  const modes = {
    vi: ['Chỉ đọc và lập kế hoạch', 'Tự quyết, từ chối việc không chắc', 'Hỏi trước mỗi thao tác', 'Tự sửa file không hỏi', 'Làm mọi thứ không hỏi'],
    en: ['Read and plan only', 'Decide alone, decline what is unsure', 'Ask before each action', 'Edit files without asking', 'Do everything without asking'],
  }
  for (const lang of ['en', 'vi']) {
    const msgs = locales(lang, 'schedules')
    assert.deepEqual(
      { on: msgs.toggle.on, off: msgs.toggle.off, runNow: msgs.runNow.title, weekly: msgs.kind.weekly },
      want[lang],
      lang,
    )
    assert.deepEqual(PERMISSION_MODES.map((m) => msgs.mode[m]), modes[lang], lang)
    assert.equal(msgs.enabled, undefined, `${lang}: the old switch label is gone`)
  }
})

test('a schedule notification opens the Schedules screen at its schedule, else the screen', () => {
  assert.deepEqual(schedulesRoute('s1'), { name: 'schedules', query: { id: 's1' } })
  assert.deepEqual(schedulesRoute(null), { name: 'schedules' })
  assert.deepEqual(schedulesRoute(undefined), { name: 'schedules' })
  assert.deepEqual(schedulesRoute(''), { name: 'schedules' })
})
