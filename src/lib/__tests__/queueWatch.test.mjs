// A message held by the quota is sent at its reset (SE-15): the reset sources,
// the dialog's choice, and the main window's timer (lib/queueWatch.ts).
// Run: node --test src/lib/__tests__/queueWatch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  budgetDialogResult, createQueueWatch, dueWatches, pendingResets, resolveReset, watchAtFromReset,
  WATCH_DELAY_MS, WATCH_MAX_LATE_MS,
} from '../queueWatch.ts'
import { dropLateWatch, fireWatch, setHeadWatch, takeBackgroundDue } from '../messageQueue.ts'

const NOW = Date.parse('2026-12-24T09:00:00.000Z')
const RESET = '2026-12-24T10:00:00.000Z'
const AT = '2026-12-24T10:01:00.000Z'
const LATER_RESET = '2026-12-24T15:00:00.000Z'
const fail = () => Promise.reject(new Error('ipc down'))
const draft = (text) => ({ text, images: [], files: [], quotes: [] })
const item = (id, watch, engine = 'claude') => ({ id, draft: draft(id), picks: { engine, permissionMode: 'default' }, ...(watch ? { watch } : {}) })

test('the reset comes from the blocked turn first, for Claude and Codex alike', async () => {
  for (const engine of ['claude', 'codex']) {
    const asked = []
    const budget = async () => { asked.push(engine); return { is_over: true, reset: LATER_RESET } }
    assert.equal(await resolveReset({ limitResume: async () => ({ reset_at: RESET, resume_at: null }), budget }, NOW), RESET)
    // Armed: `resume_at` is the stored reset itself.
    assert.equal(await resolveReset({ limitResume: async () => ({ reset_at: null, resume_at: RESET }), budget }, NOW), RESET)
    assert.deepEqual(asked, [])
  }
})

test('no detected reset: the over window of the guard\'s snapshot, per engine', async () => {
  const seen = []
  const budgetOf = (engine) => async () => { seen.push(engine); return { is_over: true, reset: LATER_RESET, rolled_over: false } }
  assert.equal(await resolveReset({ limitResume: async () => ({ reset_at: null, resume_at: null }), budget: budgetOf('claude') }, NOW), LATER_RESET)
  assert.equal(await resolveReset({ limitResume: fail, budget: budgetOf('codex') }, NOW), LATER_RESET)
  assert.deepEqual(seen, ['claude', 'codex'])
})

test('no reset known: none is guessed', async () => {
  const none = async () => ({ reset_at: null, resume_at: null })
  assert.equal(await resolveReset({ limitResume: none, budget: async () => ({ is_over: false, reset: RESET }) }, NOW), null)
  assert.equal(await resolveReset({ limitResume: none, budget: async () => ({ is_over: true, reset: RESET, rolled_over: true }) }, NOW), null)
  assert.equal(await resolveReset({ limitResume: none, budget: async () => ({ is_over: true, reset: null }) }, NOW), null)
  assert.equal(await resolveReset({ limitResume: fail, budget: fail }, NOW), null)
  // A detected reset already passed is old news: the snapshot is asked instead.
  const old = async () => ({ reset_at: '2026-12-24T08:00:00.000Z', resume_at: null })
  assert.equal(await resolveReset({ limitResume: old, budget: async () => ({ is_over: true, reset: LATER_RESET }) }, NOW), LATER_RESET)
})

test('the send time is the reset plus one minute, added once', () => {
  assert.equal(watchAtFromReset(RESET), AT)
  assert.equal(Date.parse(watchAtFromReset(RESET)) - Date.parse(RESET), WATCH_DELAY_MS)
  assert.equal(watchAtFromReset(null), null)
  assert.equal(watchAtFromReset('garbage'), null)
})

test('the dialog: Send at keeps it for the time, Send now overrides, Cancel declines', () => {
  assert.deepEqual(budgetDialogResult('confirm', AT), { at: AT })
  assert.equal(budgetDialogResult('alt', AT), true)
  assert.equal(budgetDialogResult(null, AT), null)
})

test('due: only the head of each run, not while it runs, not when not held, not fired; late past a day', () => {
  const t = Date.parse(AT)
  const queues = {
    two: { items: [item('a', { at: AT }), item('b', { at: AT })], hold: 'budget' },
    running: { items: [item('c', { at: AT })], hold: 'budget' },
    failed: { items: [item('d', { at: AT })], hold: 'failed' },
    fired: { items: [item('e', { at: AT, fired: true })], hold: 'budget' },
    early: { items: [item('f', { at: '2026-12-24T11:00:00.000Z' })], hold: 'budget' },
  }
  const isRunning = (runId) => runId === 'running'
  assert.deepEqual(dueWatches(queues, t, isRunning), [{ runId: 'two', itemId: 'a', late: false }])
  assert.deepEqual(dueWatches({ two: queues.two }, t + WATCH_MAX_LATE_MS + 1, isRunning), [{ runId: 'two', itemId: 'a', late: true }])
})

test('pending: a held head never looked at, or one refused after its fire', () => {
  const queues = {
    fresh: { items: [item('a')], hold: 'budget' },
    refused: { items: [item('b', { at: AT, fired: true })], hold: 'budget' },
    watched: { items: [item('c', { at: AT })], hold: 'budget' },
    waiting: { items: [item('d')], hold: null },
  }
  assert.deepEqual(pendingResets(queues), [
    { runId: 'fresh', itemId: 'a', kind: 'new' }, { runId: 'refused', itemId: 'b', kind: 'refused' },
  ])
})

/** The timer over a plain in-memory queue store; `resets` answers in turn. */
function harness(queues, { resets = [RESET], ready = true, running = false } = {}) {
  const calls = { sent: [], cancelled: [], told: [], resets: 0 }
  const queue = {
    queues,
    get: (runId) => queues[runId] ?? { items: [], hold: null },
    setHeadWatch(runId, itemId, kind, at) {
      const r = setHeadWatch(queue.get(runId), itemId, kind, at)
      queues[runId] = r.queue
      return r.tell
    },
    fireWatch(runId, itemId) {
      const q = queue.get(runId)
      queues[runId] = fireWatch(q, itemId)
      return queues[runId] !== q
    },
    dropLateWatch(runId, itemId) {
      const q = queue.get(runId)
      queues[runId] = dropLateWatch(q, itemId)
      return queues[runId] !== q
    },
  }
  let now = NOW
  const w = createQueueWatch({
    queue,
    isRunning: () => running,
    projectOf: () => 'p1',
    learnProjects: async () => {},
    resetOf: async () => resets[Math.min(calls.resets++, resets.length - 1)],
    cancelArm: (runId) => calls.cancelled.push(runId),
    async send(runId) {
      calls.sent.push(runId)
      // The usual background send: still over budget → held again.
      queues[runId] = takeBackgroundDue(queues[runId], { runEngine: 'claude', overBudget: calls.overBudget ?? false }).queue
    },
    tell: (kind, runId, projectId, at) => calls.told.push([kind, runId, at]),
    ready: () => ready,
    now: () => now,
  })
  return { w, calls, queues, at: (t) => { now = Date.parse(t) } }
}

test('a held head gets its time and the run\'s TR-06 arm goes; no item, no watch', async () => {
  const h = harness({ r1: { items: [item('a')], hold: 'budget' } })
  await h.w.reconcile()
  assert.deepEqual(h.queues.r1.items[0].watch, { at: AT })
  assert.deepEqual(h.calls.cancelled, ['r1'])
  const empty = harness({})
  await empty.w.reconcile()
  assert.deepEqual(empty.queues, {})
  assert.equal(empty.calls.resets, 0)
})

test('no reset known: the chip reads unknown and nothing is cancelled', async () => {
  const h = harness({ r1: { items: [item('a')], hold: 'budget' } }, { resets: [null] })
  await h.w.reconcile()
  assert.deepEqual(h.queues.r1.items[0].watch, { at: null, off: 'unknown' })
  assert.deepEqual(h.calls.cancelled, [])
})

test('nothing fires before the first plan refresh after a start', async () => {
  const h = harness({ r1: { items: [item('a', { at: AT })], hold: 'budget' } }, { ready: false })
  h.at('2026-12-24T10:02:00.000Z')
  await h.w.tick()
  assert.deepEqual(h.calls.sent, [])
})

test('its time came: sent once through the usual path; a second tick sends nothing', async () => {
  const h = harness({ r1: { items: [item('a', { at: AT }), item('b', { at: AT })], hold: 'budget' } })
  h.at('2026-12-24T10:00:30.000Z')
  await h.w.tick()
  assert.deepEqual(h.calls.sent, [])
  h.at('2026-12-24T10:01:30.000Z')
  await h.w.tick()
  await h.w.tick()
  assert.deepEqual(h.calls.sent, ['r1'])
  assert.deepEqual(h.queues.r1.items.map((i) => i.id), ['b'])
})

test('a running run waits for its turn to end', async () => {
  const h = harness({ r1: { items: [item('a', { at: AT })], hold: 'budget' } }, { running: true })
  h.at('2026-12-24T10:05:00.000Z')
  await h.w.tick()
  assert.deepEqual(h.calls.sent, [])
})

test('still over at the fire: re-watched once at a later reset, then told and kept', async () => {
  const h = harness({ r1: { items: [item('a', { at: AT })], hold: 'budget' } }, { resets: [LATER_RESET, '2026-12-25T10:00:00.000Z'] })
  h.calls.overBudget = true
  h.at('2026-12-24T10:01:30.000Z')
  await h.w.tick() // fires, refused by the budget
  await h.w.tick() // works out the later reset
  assert.deepEqual(h.queues.r1.items[0].watch, { at: '2026-12-24T15:01:00.000Z', rewatched: true })
  h.at('2026-12-24T15:02:00.000Z')
  await h.w.tick() // fires again, refused
  await h.w.tick() // no second re-watch
  assert.deepEqual(h.calls.sent, ['r1', 'r1'])
  assert.deepEqual(h.queues.r1.items[0].watch, { at: null, off: 'over' })
  assert.equal(h.queues.r1.hold, 'budget')
  assert.deepEqual(h.calls.told, [['over', 'r1', null]])
})

test('reopened more than a day late: dropped and told, not sent; less than a day: sent', async () => {
  const late = harness({ r1: { items: [item('a', { at: AT })], hold: 'budget' } })
  late.at('2026-12-25T10:02:00.000Z')
  await late.w.tick()
  assert.deepEqual(late.calls.sent, [])
  assert.deepEqual(late.queues.r1.items[0].watch, { at: null, off: 'late' })
  assert.deepEqual(late.calls.told, [['late', 'r1', AT]])
  const soon = harness({ r1: { items: [item('a', { at: AT })], hold: 'budget' } })
  soon.at('2026-12-25T09:00:00.000Z')
  await soon.w.tick()
  assert.deepEqual(soon.calls.sent, ['r1'])
})

test('a TR-06 arm on a run with a schedule is cancelled; without one it stays', () => {
  const h = harness({
    r1: { items: [item('a', { at: AT })], hold: 'budget' }, r2: { items: [item('b')], hold: 'budget' },
    // A time behind an unscheduled head can never fire: the arm stays.
    r4: { items: [item('c', { at: null, off: 'user' }), item('d', { at: AT })], hold: 'budget' },
    // Nor does a scheduled head held for the user (a returned steer, a failed or stopped turn).
    r5: { items: [item('e', { at: AT })], hold: 'steer' },
    r6: { items: [item('f', { at: AT })], hold: 'failed' },
    r7: { items: [item('g', { at: AT })], hold: 'cancelled' },
  })
  h.w.limitResumeChanged('r1')
  h.w.limitResumeChanged('r2')
  h.w.limitResumeChanged('r3')
  for (const runId of ['r4', 'r5', 'r6', 'r7']) h.w.limitResumeChanged(runId)
  assert.deepEqual(h.calls.cancelled, ['r1'])
})

test('a run whose project is not known yet is looked up once', async () => {
  const learned = []
  let known = false
  const queues = { r1: { items: [item('a')], hold: 'budget' } }
  const setHead = (r, i, k, at) => {
    queues[r] = setHeadWatch(queues[r], i, k, at).queue
    return null
  }
  const w = createQueueWatch({
    queue: { queues, get: (id) => queues[id], setHeadWatch: setHead, fireWatch: () => false, dropLateWatch: () => false },
    isRunning: () => false,
    projectOf: () => (known ? 'p1' : null),
    learnProjects: async (ids) => { learned.push(...ids); known = true },
    resetOf: async () => RESET,
    cancelArm: () => {},
    send: async () => {},
    tell: () => {},
    ready: () => true,
    now: () => NOW,
  })
  await w.tick()
  assert.deepEqual(learned, ['r1'])
  assert.deepEqual(queues.r1.items[0].watch, { at: AT })
})
