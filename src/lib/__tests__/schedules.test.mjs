// Unit tests for lib/schedules.ts (the Schedules screen's editor form).
// Run: node --test src/lib/__tests__/schedules.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  PERMISSION_MODES,
  SCHEDULE_WRITE_TOOL,
  canRunNow,
  pausedByFailures,
  runNowToast,
  emptyForm,
  formError,
  formFromSchedule,
  inputFromForm,
  timingFromForm,
  timingSummary,
  toggleWeekday,
  trashSchedule,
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
  ...patch,
})

test('a new form is a weekday-morning plan-mode schedule on the default engine', () => {
  const f = emptyForm('p1')
  assert.deepEqual(timingFromForm(f), { kind: 'daily', time: '09:00' })
  assert.equal(f.permission_mode, 'plan')
  assert.equal(inputFromForm(filled()).engine, null)
})

test('the input carries the timing of the chosen kind only, in the Rust shape', () => {
  assert.deepEqual(inputFromForm(filled({ kind: 'interval', every_minutes: 30 })), {
    id: null,
    project_id: 'p1',
    name: 'Morning PRs',
    prompt: 'Review PRs',
    engine: null,
    permission_mode: 'plan',
    timing: { kind: 'interval', every_minutes: 30 },
  })
  assert.deepEqual(timingFromForm(filled({ kind: 'weekly', weekdays: [5, 1, 5], time: '07:30' })), {
    kind: 'weekly',
    weekdays: [1, 5],
    time: '07:30',
  })
  assert.deepEqual(timingFromForm(filled({ kind: 'once', once_at: '2026-11-09T07:15' })), { kind: 'once', at: '2026-11-09T07:15' })
})

test('a stored schedule round-trips through the form', () => {
  for (const timing of [
    { kind: 'interval', every_minutes: 45 },
    { kind: 'daily', time: '08:30' },
    { kind: 'weekly', weekdays: [0, 6], time: '10:00' },
    { kind: 'once', at: '2026-12-01T06:00' },
  ]) {
    const f = formFromSchedule(schedule(timing))
    assert.deepEqual(inputFromForm(f), {
      id: 's1',
      project_id: 'p1',
      name: 'n',
      prompt: 'p',
      engine: 'codex',
      permission_mode: 'acceptEdits',
      timing,
    })
  }
  // An unreadable timing opens on the default one.
  assert.deepEqual(timingFromForm(formFromSchedule(schedule(null))), { kind: 'daily', time: '09:00' })
})

test('formError names the first field the backend would refuse', () => {
  assert.equal(formError(filled()), null)
  const cases = [
    [{ project_id: '' }, 'project'],
    [{ name: '   ' }, 'name'],
    [{ name: 'x'.repeat(201) }, 'name'],
    [{ prompt: '' }, 'prompt'],
    [{ kind: 'interval', every_minutes: 0 }, 'every_minutes'],
    [{ kind: 'interval', every_minutes: 1.5 }, 'every_minutes'],
    [{ kind: 'interval', every_minutes: 7 * 24 * 60 + 1 }, 'every_minutes'],
    [{ kind: 'daily', time: '8:30' }, 'time'],
    [{ kind: 'weekly', time: '24:00' }, 'time'],
    [{ kind: 'weekly', weekdays: [] }, 'weekdays'],
    [{ kind: 'once', once_at: '' }, 'once_at'],
    [{ kind: 'once', once_at: '2026-11-09T07:15:00' }, 'once_at'],
  ]
  for (const [patch, want] of cases) assert.equal(formError(filled(patch)), want, JSON.stringify(patch))
  // Fields of another kind do not count.
  assert.equal(formError(filled({ kind: 'interval', time: 'bad', once_at: '' })), null)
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
  assert.deepEqual(timingSummary({ kind: 'daily', time: '08:30' }), { key: 'daily', params: { time: '08:30' } })
  assert.deepEqual(timingSummary({ kind: 'weekly', weekdays: [1, 3], time: '08:30' }), {
    key: 'weekly',
    params: { time: '08:30', days: [1, 3] },
  })
  assert.deepEqual(timingSummary({ kind: 'once', at: '2026-11-09T07:15' }), { key: 'once', params: { at: '09/11/2026 07:15' } })
  assert.deepEqual(timingSummary(null), { key: 'invalid', params: {} })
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
  const view = readFileSync(new URL('../../views/SchedulesView.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(view, /confirm\(/, 'no confirm before a delete that can be undone')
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
  const empty = view.match(/<EmptyState[\s\S]*?<\/EmptyState>/)?.[0] ?? ''
  assert.match(empty, /:hint="t\(noProjects \? 'schedules\.needProject' : 'schedules\.emptyHint'\)"/)
  assert.match(empty, /@click="openNew"/)
  assert.match(empty, /@click="router\.push\('\/projects'\)"/)
  assert.match(empty, /t\('schedules\.openProjects'\)/)
  assert.match(view, /:disabled="noProjects" :title="noProjects \? t\('schedules\.needProject'\) : undefined"/, 'the disabled New says why')
  for (const lang of ['en', 'vi']) {
    const msgs = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/schedules.json`, import.meta.url), 'utf8'))
    for (const k of ['emptyHint', 'needProject', 'openProjects']) assert.ok(msgs[k]?.trim(), `${lang} schedules.${k}`)
  }
})
