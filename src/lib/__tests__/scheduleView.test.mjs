// Unit tests for lib/scheduleView.ts (Schedules list + drawer rules).
// Run: node --test src/lib/__tests__/scheduleView.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { emptyForm, formFromSchedule } from '../schedules.ts'
import {
  canSubmit,
  canToggle,
  defaultProjectId,
  deleteWithConfirm,
  drawerMode,
  endsListedRun,
  engineToSave,
  groupSchedules,
  idFromQuery,
  inputToSave,
  isDirty,
  leavesDrawer,
  projectFilterOptions,
  modeRisk,
  needsAttention,
  nextRunIn,
  pickMode,
  saveAndEnable,
  showSkeleton,
  switchedOffBySave,
  tabFromQuery,
  tabQuery,
  withSaved,
  withSchedule,
  withSchedulesQuery,
} from '../scheduleView.ts'

const sched = (id, patch = {}) => ({
  id,
  project_id: 'p1',
  name: `S ${id}`,
  prompt: 'Do it',
  engine: 'claude',
  permission_mode: 'plan',
  timing: { kind: 'daily', time: '09:00' },
  enabled: true,
  proposed: false,
  next_run_at: null,
  last_run_at: null,
  last_run_id: null,
  last_status: null,
  last_message: null,
  created_at: '2026-12-01T00:00:00Z',
  updated_at: '2026-12-01T00:00:00Z',
  consecutive_failures: 0,
  paused_reason: null,
  ...patch,
})

const ids = (groups) => groups.map((g) => [g.key, g.items.map((s) => s.id)])

test('groupSchedules: proposal, pause, unreadable timing and an enabled failure need attention', () => {
  const list = [
    sched('on1'),
    sched('prop', { enabled: false, proposed: true }),
    sched('paused', { enabled: false, paused_reason: 'repeated_failures' }),
    sched('bad', { timing: null }),
    sched('err', { last_status: 'error' }),
    sched('offErr', { enabled: false, last_status: 'error' }),
    sched('off1', { enabled: false }),
    sched('on2', { last_status: 'skipped' }),
  ]
  assert.deepEqual(ids(groupSchedules(list, null)), [
    ['attention', ['prop', 'paused', 'bad', 'err']],
    ['on', ['on1', 'on2']],
    ['off', ['offErr', 'off1']],
  ])
  assert.equal(needsAttention(sched('x', { enabled: false, last_status: 'error' })), false, 'a failure of an off schedule waits for nobody')
})

test('groupSchedules: an enabled schedule with pin issues or blocked by its last session needs attention; an off one stays off', () => {
  const issue = { code: 'schedule_account_pin_missing', severity: 'warning', field: 'account', params: {} }
  const list = [
    sched('issue', { issues: [issue] }),
    sched('blocked', { last_status: 'skipped', blocked_by_run_id: 'r1' }),
    sched('fine', { issues: [], blocked_by_run_id: null }),
    sched('offIssue', { enabled: false, issues: [issue] }),
    sched('offBlocked', { enabled: false, blocked_by_run_id: 'r2' }),
  ]
  assert.deepEqual(ids(groupSchedules(list, null)), [
    ['attention', ['issue', 'blocked']],
    ['on', ['fine']],
    ['off', ['offIssue', 'offBlocked']],
  ])
  assert.equal(needsAttention(sched('x')), false, 'no issues field (a save result) is no issue')
})

test('groupSchedules: the Project filter keeps that project only and empty groups are left out', () => {
  const list = [sched('a'), sched('b', { project_id: 'p2', enabled: false }), sched('c', { project_id: 'p2' })]
  assert.deepEqual(ids(groupSchedules(list, 'p2')), [['on', ['c']], ['off', ['b']]])
  assert.deepEqual(ids(groupSchedules(list, 'p1')), [['on', ['a']]])
  assert.deepEqual(groupSchedules(list, 'p9'), [])
  assert.deepEqual(groupSchedules([], null), [])
})

test('nextRunIn: nothing when off or without a slot; due, minutes, hours, days with the time', () => {
  const now = new Date(2026, 11, 31, 8, 0).getTime()
  const at = (ms) => new Date(now + ms).toISOString()
  const MIN = 60_000
  assert.equal(nextRunIn(null, true, now), null)
  assert.equal(nextRunIn(at(MIN), false, now), null, 'off')
  assert.equal(nextRunIn('not a date', true, now), null)
  assert.deepEqual(nextRunIn(at(-5 * MIN), true, now), { key: 'due', n: 0, at: '07:55' })
  assert.deepEqual(nextRunIn(at(0), true, now), { key: 'due', n: 0, at: '08:00' })
  assert.deepEqual(nextRunIn(at(30_000), true, now), { key: 'minutes', n: 1, at: '08:00' })
  assert.deepEqual(nextRunIn(at(59 * MIN), true, now), { key: 'minutes', n: 59, at: '08:59' })
  assert.deepEqual(nextRunIn(at(59 * MIN + 30_000), true, now), { key: 'hours', n: 1, at: '08:59' }, 'never "in 0 h"')
  assert.deepEqual(nextRunIn(at(60 * MIN), true, now), { key: 'hours', n: 1, at: '09:00' })
  assert.deepEqual(nextRunIn(at(2 * 60 * MIN), true, now), { key: 'hours', n: 2, at: '10:00' })
  assert.deepEqual(nextRunIn(at((23 * 60 + 59) * MIN), true, now), { key: 'hours', n: 23, at: '01/01/2027 07:59' }, 'tomorrow shows the date')
  assert.deepEqual(nextRunIn(at(24 * 60 * MIN), true, now), { key: 'days', n: 1, at: '01/01/2027 08:00' })
  assert.deepEqual(nextRunIn(at(3 * 24 * 60 * MIN), true, now), { key: 'days', n: 3, at: '03/01/2027 08:00' })
  // Later today keeps the short time.
  assert.equal(nextRunIn(at(15 * 60 * MIN), true, now).at, '23:00')
})

test('canToggle: off is always allowed; on needs a reviewed schedule with a slot left', () => {
  const now = new Date(2026, 11, 31, 8, 0).getTime()
  assert.equal(canToggle(sched('a', { enabled: true, timing: null }), now), true)
  assert.equal(canToggle(sched('a', { enabled: false }), now), true)
  assert.equal(canToggle(sched('a', { enabled: false, proposed: true }), now), false)
  assert.equal(canToggle(sched('a', { enabled: false, timing: { kind: 'once', at: '2026-12-31T07:59' } }), now), false)
  assert.equal(canToggle(sched('a', { enabled: false, timing: { kind: 'once', at: '2026-12-31T08:01' } }), now), true)
})

test('modeRisk: edits without asking warn, everything without asking is a danger', () => {
  assert.equal(modeRisk('acceptEdits'), 'warning')
  assert.equal(modeRisk('bypassPermissions'), 'danger')
  for (const m of ['plan', 'auto', 'default', 'other']) assert.equal(modeRisk(m), 'neutral', m)
})

test('isDirty: an opened schedule is clean, also with no engine and unsorted days; a change makes it dirty', () => {
  const s = sched('a', { engine: null, timing: { kind: 'weekly', weekdays: [5, 1, 3], time: '07:00' } })
  const base = formFromSchedule(s)
  assert.equal(isDirty(formFromSchedule(s), base), false)
  assert.equal(isDirty({ ...base, name: 'Other' }, base), true)
  assert.equal(isDirty({ ...base, name: ` ${base.name} ` }, base), false, 'what is saved is trimmed')
  assert.equal(isDirty({ ...base, engine: 'codex' }, base), true)
  const off = { ...base, weekdays: base.weekdays.filter((d) => d !== 3) }
  assert.equal(isDirty(off, base), true)
  assert.equal(isDirty({ ...off, weekdays: [...off.weekdays, 3] }, base), false, 'a day off and on again')
  // Another kind's hidden value is not saved, so it is not a change.
  assert.equal(isDirty({ ...base, every_n: 15 }, base), false)
  // The times are compared as saved: reordered or typed twice is no change.
  const times = formFromSchedule(sched('b', { timing: { kind: 'weekly', weekdays: [1], times: ['08:30', '17:00'] } }))
  assert.equal(isDirty({ ...times, times: ['17:00', '08:30'] }, times), false)
  assert.equal(isDirty({ ...times, times: ['08:30', '17:00', '17:00'] }, times), false)
  assert.equal(isDirty({ ...times, times: ['08:30', '17:30'] }, times), true)
  // A daily schedule opens on "pick days" with all seven and stays daily: unchanged, it is clean.
  const daily = formFromSchedule(sched('c', { timing: { kind: 'daily', times: ['09:00'] } }))
  assert.equal(isDirty(formFromSchedule(sched('c', { timing: { kind: 'daily', times: ['09:00'] } })), daily), false)
  assert.equal(isDirty({ ...daily, kind: 'interval' }, daily), true, 'another kind is a change')
  assert.equal(isDirty({ ...daily, kind: 'interval', every_n: 5 }, daily), true)
  assert.equal(isDirty({ ...daily, kind: 'weekly', every_n: 5 }, daily), false, 'back on its kind, the other kind\'s values do not count')
  assert.equal(isDirty({ ...daily, catch_up: 'skip' }, daily), true)
})

test('drawerMode and canSubmit: an edit needs a change, a new schedule or a proposal only a valid form', () => {
  assert.equal(drawerMode(null), 'create')
  assert.equal(drawerMode(sched('a', { proposed: true })), 'review')
  assert.equal(drawerMode(sched('a')), 'edit')
  assert.equal(canSubmit('edit', null, false, false, null), false, 'unchanged')
  assert.equal(canSubmit('edit', null, true, false, null), true, 'an edit keeps a schedule without engine as it is')
  assert.equal(canSubmit('review', null, false, false, 'claude'), true, 'saving a proposal is its review')
  assert.equal(canSubmit('create', null, false, false, 'codex'), true)
  assert.equal(canSubmit('create', 'name', true, false, 'claude'), false, 'invalid')
  assert.equal(canSubmit('edit', 'prompt', true, false, 'claude'), false, 'invalid')
  assert.equal(canSubmit('create', null, true, true, 'claude'), false, 'saving already: no double save')
  // Settings not loaded and no radio picked: the engine to pin is unknown, so a new or reviewed one waits.
  assert.equal(canSubmit('create', null, true, false, null), false, 'new: engine unknown')
  assert.equal(canSubmit('review', null, false, false, null), false, 'proposal: engine unknown')
  assert.equal(canSubmit('create', null, false, false, engineToSave({ engine: '' }, 'create', null)), false)
  assert.equal(canSubmit('create', null, false, false, engineToSave({ engine: 'codex' }, 'create', null)), true, 'a picked engine is known')
})

test('engineToSave: a new schedule pins the effective engine, an old one without engine keeps none', () => {
  assert.equal(engineToSave({ engine: '' }, 'create', 'codex'), 'codex')
  assert.equal(engineToSave({ engine: '' }, 'review', 'claude'), 'claude')
  assert.equal(engineToSave({ engine: 'claude' }, 'create', 'codex'), 'claude')
  assert.equal(engineToSave({ engine: '' }, 'create', null), null, 'settings not loaded yet')
  assert.equal(engineToSave({ engine: '' }, 'edit', 'codex'), null)
  assert.equal(engineToSave({ engine: 'claude' }, 'edit', 'codex'), 'claude')
  const legacy = formFromSchedule(sched('a', { engine: null }))
  assert.equal(inputToSave({ ...legacy, name: 'Renamed' }, 'edit', 'codex').engine, null)
  assert.equal(inputToSave({ ...emptyForm('p1'), name: 'n', prompt: 'p' }, 'create', 'codex').engine, 'codex')
})

test('saving an edit keeps the account, model and effort pins, and isDirty sees a pin change', () => {
  const s = sched('a', { account_id: 'acc-1', model: 'claude-opus-4-1', effort: 'high' })
  const base = formFromSchedule(s)
  const input = inputToSave({ ...base, name: 'Renamed' }, 'edit', 'claude')
  assert.deepEqual([input.account_id, input.model, input.effort], ['acc-1', 'claude-opus-4-1', 'high'])
  assert.equal(isDirty(formFromSchedule(s), base), false)
  assert.equal(isDirty({ ...base, model: '' }, base), true, 'back to Follow Project is a change')
})

test('defaultProjectId: the query, else the filter, else the first project', () => {
  const projects = [{ id: 'p1' }, { id: 'p2' }, { id: 'p3' }]
  assert.equal(defaultProjectId(['p3', 'p2'], projects), 'p3')
  assert.equal(defaultProjectId(['gone', 'p2'], projects), 'p2')
  assert.equal(defaultProjectId([null, undefined, 42], projects), 'p1')
  assert.equal(defaultProjectId(['p1'], []), '')
})

test('saveAndEnable: saves then switches on; a failed switch keeps the saved schedule and deletes nothing', async () => {
  const saved = sched('new', { enabled: false })
  const calls = []
  const ok = async (cmd, args) => {
    calls.push([cmd, args])
    return cmd === 'save_schedule' ? saved : { ...saved, enabled: true }
  }
  const input = { id: null, name: 'n' }
  const r = await saveAndEnable({ invoke: ok }, input)
  assert.deepEqual(calls, [['save_schedule', { input }], ['set_schedule_enabled', { id: 'new', enabled: true }]])
  assert.equal(r.status, 'enabled')
  assert.equal(r.schedule.enabled, true)

  calls.length = 0
  const boom = new Error('schedule_no_time_left: no slot')
  const failEnable = async (cmd, args) => {
    calls.push([cmd, args])
    if (cmd === 'set_schedule_enabled') throw boom
    return saved
  }
  const r2 = await saveAndEnable({ invoke: failEnable }, input)
  assert.equal(r2.status, 'saved-not-enabled')
  assert.equal(r2.schedule, saved)
  assert.equal(r2.error, boom)
  assert.deepEqual(calls.map(([c]) => c), ['save_schedule', 'set_schedule_enabled'], 'no delete_schedule')

  calls.length = 0
  const failSave = async (cmd, args) => {
    calls.push([cmd, args])
    throw new Error('invalid')
  }
  await assert.rejects(saveAndEnable({ invoke: failSave }, input), /invalid/)
  assert.equal(calls.length, 1, 'nothing switched on when nothing was saved')
})

test('switchedOffBySave: only an enabled schedule that comes back off', () => {
  assert.equal(switchedOffBySave({ enabled: true }, { enabled: false }), true)
  assert.equal(switchedOffBySave({ enabled: true }, { enabled: true }), false)
  assert.equal(switchedOffBySave({ enabled: false }, { enabled: false }), false)
})

test('pickMode: "do everything" asks once; cancel keeps the current mode', async () => {
  let asked = 0
  const answer = (v) => async () => {
    asked++
    return v
  }
  assert.equal(await pickMode('plan', 'bypassPermissions', answer(false)), 'plan')
  assert.equal(await pickMode('auto', 'bypassPermissions', answer(true)), 'bypassPermissions')
  assert.equal(asked, 2)
  assert.equal(await pickMode('bypassPermissions', 'bypassPermissions', answer(false)), 'bypassPermissions', 'already stored: no ask')
  assert.equal(await pickMode('bypassPermissions', 'plan', answer(false)), 'plan')
  assert.equal(await pickMode('plan', 'acceptEdits', answer(false)), 'acceptEdits')
  assert.equal(asked, 2, 'other modes never ask')
})

test('deleteWithConfirm: an enabled schedule asks first, an off one goes straight to the Trash', async () => {
  const run = async (enabled, answer) => {
    const log = []
    const done = await deleteWithConfirm(
      { confirm: async () => (log.push('confirm'), answer), trash: async () => void log.push('trash') },
      { enabled },
    )
    return { done, log }
  }
  assert.deepEqual(await run(true, false), { done: false, log: ['confirm'] })
  assert.deepEqual(await run(true, true), { done: true, log: ['confirm', 'trash'] })
  assert.deepEqual(await run(false, false), { done: true, log: ['trash'] })
})

test('showSkeleton: only for the first load', () => {
  assert.equal(showSkeleton(true, false), true)
  assert.equal(showSkeleton(true, true), false)
  assert.equal(showSkeleton(false, false), false)
})

test('idFromQuery: waits for the list, opens a known id, drops an unknown one', () => {
  const list = [{ id: 'a' }, { id: 'b' }]
  assert.deepEqual(idFromQuery({}, list, true), { open: null, dropId: false })
  assert.deepEqual(idFromQuery({ id: 'b' }, list, false), { open: 'b', dropId: false })
  assert.deepEqual(idFromQuery({ id: 'gone' }, [], false), { open: null, dropId: false }, 'not loaded yet')
  assert.deepEqual(idFromQuery({ id: 'gone' }, list, true), { open: null, dropId: true })
  assert.deepEqual(idFromQuery({ id: ['a', 'b'] }, list, true), { open: 'a', dropId: false })
})

test('withSchedulesQuery keeps other keys (history filters) and removes a key set to undefined', () => {
  const current = { schedule: 's1', result: 'failed', trigger: 'manual', engine: 'codex', from: '2026-12-01', to: '2026-12-31', q: 'x', page: '2', per: '50', id: 'a' }
  const next = withSchedulesQuery(current, { id: 'b', tab: undefined })
  assert.deepEqual(next, { ...current, id: 'b' })
  assert.deepEqual(withSchedulesQuery(current, { id: undefined }).id, undefined)
  assert.ok(!('id' in withSchedulesQuery(current, { id: undefined })))
  assert.equal(current.id, 'a', 'the current query is not changed')
})

test('tabFromQuery', () => {
  assert.equal(tabFromQuery({ tab: 'history' }), 'history')
  assert.equal(tabFromQuery({ tab: 'other' }), 'config')
  assert.equal(tabFromQuery({}), 'config')
})

test('withSchedule replaces by id or appends', () => {
  const a = sched('a')
  const b = sched('b')
  const a2 = { ...a, name: 'new' }
  assert.deepEqual(withSchedule([a, b], a2).map((s) => s.name), ['new', 'S b'])
  assert.deepEqual(withSchedule([a], b).map((s) => s.id), ['a', 'b'])
})

test('endsListedRun: a turn end of a run some schedule shows as its last one reloads the list', () => {
  const list = [sched('a', { last_run_id: 'r1' }), sched('b')]
  assert.equal(endsListedRun({ run_id: 'r1', unread: true }, list), true)
  assert.equal(endsListedRun({ run_id: 'r2', unread: true }, list), false, 'another session')
  assert.equal(endsListedRun({ run_id: 'r1', unread: false }, list), false, 'marked read: nothing ended')
  assert.equal(endsListedRun(null, list), false)
  assert.equal(endsListedRun({ unread: true }, list), false)
})

test('withSaved: a saved copy keeps the blocked session and the findings of the fields the save left alone', () => {
  const issue = (field, code) => ({ code, severity: 'warning', field, params: {} })
  const old = sched('a', { account_id: 'gone', model: 'claude-opus-4-1', issues: [issue('account', 'pin'), issue('model', 'gone')], blocked_by_run_id: 'r1' })
  const list = [sched('x'), old]
  // A save returns issues: [] and no blocked session (only list_schedules fills them).
  const renamed = withSaved(list, { ...old, name: 'Renamed', issues: [], blocked_by_run_id: null })
  assert.equal(renamed[1].name, 'Renamed')
  assert.deepEqual(renamed[1].issues.map((i) => i.code), ['pin', 'gone'], 'kept: those fields did not change')
  assert.equal(renamed[1].blocked_by_run_id, 'r1')
  const fixed = withSaved(list, { ...old, model: null, issues: [], blocked_by_run_id: null })
  assert.deepEqual(fixed[1].issues.map((i) => i.code), ['pin'], 'dropped: the model the finding was about changed')
  const added = withSaved(list, sched('new', { issues: [] }))
  assert.deepEqual(added.map((s) => s.id), ['x', 'a', 'new'])
  assert.deepEqual(added[2].issues, [])
})

test('tabQuery: the config tab has no key, and a tab pick closes the drawer', () => {
  assert.deepEqual(tabQuery('history'), { tab: 'history', id: undefined })
  assert.deepEqual(tabQuery('config'), { tab: undefined, id: undefined })
})

test('leavesDrawer: another schedule id or the other tab leaves the open drawer; other keys do not', () => {
  assert.equal(leavesDrawer({ id: 'b' }, { id: 'a' }), true)
  assert.equal(leavesDrawer({}, { id: 'a' }), true, 'closed')
  assert.equal(leavesDrawer({ id: 'a', tab: 'history' }, { id: 'a' }), true)
  assert.equal(leavesDrawer({ id: 'a', project: 'p2' }, { id: 'a', project: 'p1' }), false, 'the filter keeps it open')
  assert.equal(leavesDrawer({ id: 'a', tab: 'config' }, { id: 'a' }), false, 'config is the default tab')
})

test('projectFilterOptions: all Projects first, then each Project by name', () => {
  assert.deepEqual(projectFilterOptions([{ id: 'p1', name: 'Shop' }, { id: 'p2', name: 'API' }], 'All'), [
    { value: '', label: 'All' },
    { value: 'p1', label: 'Shop' },
    { value: 'p2', label: 'API' },
  ])
  assert.deepEqual(projectFilterOptions([], 'All'), [{ value: '', label: 'All' }])
})
