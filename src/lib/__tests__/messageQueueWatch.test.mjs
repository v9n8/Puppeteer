// A message held by the quota is sent at its reset (SE-15): the schedule on the
// queue item (lib/messageQueue.ts) and the store actions over it.
// Run: node --test src/lib/__tests__/messageQueueWatch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import {
  canSchedule, dropLateWatch, editQueued, emptyQueue, enqueue, fireWatch, hasLiveWatch, liveWatchAt, pendingWatch,
  requeue, sanitizeQueue, scheduleQueued, setHeadWatch, takeBackgroundDue, takeQueued, unwatchQueued, withSteerId,
} from '../messageQueue.ts'

const AT = '2026-12-24T10:01:00.000Z'
const LATER = '2026-12-24T15:01:00.000Z'
const picks = { engine: 'claude', permissionMode: 'default' }
const draft = (text) => ({ text, images: [], files: [], quotes: [] })
const held = (items, watch) => ({ items: items.map((id, i) => ({ id, draft: draft(id), picks, ...(i === 0 && watch ? { watch } : {}) })), hold: 'budget' })

test('Send at queues the whole message last, held for the budget, with its time', () => {
  const full = {
    text: 'fix it', images: [{ media_type: 'image/png', data: 'AA==' }], files: [{ name: 'a.ts', path: '/r/a.ts' }],
    quotes: [{ id: 'q1', kind: 'text', excerpt: 'line' }],
  }
  const q = scheduleQueued({ ...enqueue(emptyQueue(), 'a', draft('first'), picks), due: true }, 'b', full, picks, AT)
  assert.equal(q.hold, 'budget')
  assert.equal(q.due, undefined)
  assert.deepEqual(q.items.map((i) => i.id), ['a', 'b'])
  assert.deepEqual(q.items[1], { id: 'b', draft: full, picks, watch: { at: AT } })
  // The head goes first, so it takes the same time.
  assert.deepEqual(q.items[0].watch, { at: AT })
})

test('Send at behind a head the user unscheduled: the head takes the time, so the new one can go', () => {
  const q = scheduleQueued(held(['a'], { at: null, off: 'user' }), 'b', draft('x'), picks, AT)
  assert.deepEqual(q.items[0].watch, { at: AT })
  const sent = takeBackgroundDue(fireWatch(q, 'a'), { runEngine: 'claude', overBudget: false })
  assert.equal(sent.send.id, 'a')
  assert.deepEqual(sent.queue.items.map((i) => i.id), ['b'])
  assert.equal(sent.queue.hold, null)
  const empty = emptyQueue()
  assert.equal(scheduleQueued(empty, 'b', draft('  '), picks, AT), empty)
})

test('the schedule survives an edit, a steer id, a take and a requeue, and a reload', () => {
  const q = held(['a', 'b'], { at: AT })
  assert.deepEqual(editQueued(q, 'a', 'new text').items[0].watch, { at: AT })
  assert.deepEqual(withSteerId(q.items[0], 's1').watch, { at: AT })
  const { item } = takeQueued(q, 'a')
  assert.deepEqual(requeue(emptyQueue(), item, 'budget').items[0].watch, { at: AT })
  const stored = JSON.parse(JSON.stringify({ ...q, items: [{ ...q.items[0], watch: { at: AT, fired: true, rewatched: true } }, q.items[1]] }))
  assert.deepEqual(sanitizeQueue(stored).items[0].watch, { at: AT, fired: true, rewatched: true })
})

test('a broken stored schedule is dropped, the message kept', () => {
  for (const watch of [{ at: 'not a time' }, 'x', 5]) {
    const q = sanitizeQueue({ items: [{ id: 'a', draft: draft('a'), watch }], hold: 'budget' })
    assert.equal(q.items[0].watch, undefined, JSON.stringify(watch))
  }
  const q = sanitizeQueue({ items: [{ id: 'a', draft: draft('a'), watch: { at: null, off: 'nope', fired: 'yes' } }], hold: 'budget' })
  assert.deepEqual(q.items[0].watch, { at: null })
})

test('only the head can fire: a time behind an unscheduled head is not live', () => {
  const q = { items: [{ id: 'a', draft: draft('a'), watch: { at: null, off: 'user' } }, { id: 'b', draft: draft('b'), watch: { at: AT } }], hold: 'budget' }
  assert.equal(hasLiveWatch(q), false)
  assert.equal(hasLiveWatch(held(['a', 'b'], { at: AT })), true)
})

test('a scheduled head held for the user (steer, failed, cancelled) is not live: it cannot fire', () => {
  for (const hold of ['steer', 'failed', 'cancelled']) assert.equal(hasLiveWatch({ ...held(['a'], { at: AT }), hold }), false, hold)
})

test('Unschedule on the head unschedules the ones behind it, which only go after it', () => {
  const q = unwatchQueued(scheduleQueued(held(['a']), 'b', draft('b'), picks, AT), 'a')
  assert.deepEqual(q.items.map((i) => i.watch), [{ at: null, off: 'user' }, { at: null, off: 'user' }])
  const behind = unwatchQueued(scheduleQueued(held(['a']), 'b', draft('b'), picks, AT), 'b')
  assert.deepEqual(behind.items.map((i) => i.watch), [{ at: AT }, { at: null, off: 'user' }])
})

test('Send at is not offered on a queue waiting for the user (steer, failed, cancelled)', () => {
  for (const hold of ['steer', 'failed', 'cancelled']) assert.equal(canSchedule({ ...held(['a']), hold }), false, hold)
  assert.equal(canSchedule(emptyQueue()), true)
  assert.equal(canSchedule(held(['a'])), true)
})

test('Unschedule keeps the message held, never scheduled by itself again', () => {
  const q = unwatchQueued(held(['a'], { at: AT }), 'a')
  assert.deepEqual(q.items[0].watch, { at: null, off: 'user' })
  assert.equal(q.hold, 'budget')
  assert.equal(pendingWatch(q), null)
  assert.equal(liveWatchAt(q.items[0]), null)
})

test('a head held for the budget with no schedule gets one, or reads unknown', () => {
  const q = held(['a'])
  assert.equal(pendingWatch(q), 'new')
  assert.equal(pendingWatch({ ...q, hold: 'failed' }), null)
  assert.deepEqual(setHeadWatch(q, 'a', 'new', AT).queue.items[0].watch, { at: AT })
  assert.deepEqual(setHeadWatch(q, 'a', 'new', null).queue.items[0].watch, { at: null, off: 'unknown' })
  // The queue moved on meanwhile: nothing changes.
  assert.equal(setHeadWatch(q, 'b', 'new', AT).queue, q)
  assert.equal(setHeadWatch(held(['a'], { at: AT }), 'a', 'new', LATER).queue.items[0].watch.at, AT)
})

test('a fire marks the queue due once; a second fire changes nothing', () => {
  const q = scheduleQueued(held(['a']), 'b', draft('b'), picks, AT)
  const fired = fireWatch(q, 'a')
  assert.equal(fired.hold, null)
  assert.equal(fired.due, true)
  assert.deepEqual(fired.items[0].watch, { at: AT, fired: true })
  assert.equal(hasLiveWatch(fired), false)
  // The ones behind it go at the next turn end, not at a time already past.
  assert.equal(fired.items[1].watch, undefined)
  assert.equal(fireWatch(fired, 'a'), fired)
  assert.equal(fireWatch(held(['a']), 'a').due, undefined)
})

test('still over at the fire: held again, moved to a later reset once, then told and kept', () => {
  const fired = fireWatch(held(['a'], { at: AT }), 'a')
  const refused = takeBackgroundDue(fired, { runEngine: 'claude', overBudget: true })
  assert.equal(refused.outcome, 'budget')
  assert.equal(refused.queue.hold, 'budget')
  assert.equal(pendingWatch(refused.queue), 'refused')
  const again = setHeadWatch(refused.queue, 'a', 'refused', LATER)
  assert.equal(again.tell, null)
  assert.deepEqual(again.queue.items[0].watch, { at: LATER, rewatched: true })
  const second = { ...fireWatch(again.queue, 'a'), hold: 'budget', due: undefined }
  const end = setHeadWatch(second, 'a', 'refused', '2026-12-25T10:01:00.000Z')
  assert.equal(end.tell, 'over')
  assert.deepEqual(end.queue.items[0].watch, { at: null, off: 'over' })
  assert.equal(end.queue.items.length, 1)
})

test('a refused fire with no later reset ends the schedule and tells', () => {
  const refused = { ...fireWatch(held(['a'], { at: AT }), 'a'), hold: 'budget' }
  for (const at of [null, AT, '2026-12-24T09:00:00.000Z']) {
    const r = setHeadWatch(refused, 'a', 'refused', at)
    assert.equal(r.tell, 'over', String(at))
    assert.deepEqual(r.queue.items[0].watch, { at: null, off: 'over' })
  }
})

test('more than a day late: dropped, still held for the budget', () => {
  const q = dropLateWatch(held(['a'], { at: AT }), 'a')
  assert.deepEqual(q.items[0].watch, { at: null, off: 'late' })
  assert.equal(q.hold, 'budget')
  assert.equal(dropLateWatch(q, 'a'), q)
})

// ── Store actions (stores/messageQueue.ts) ─────────────────────────────────
const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'message-queue-watch-'))
test.after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const pinia = u('node_modules/pinia/dist/pinia.mjs')
const storeFile = path.join(tmp, 'messageQueue.ts')
fs.writeFileSync(storeFile, fs.readFileSync(path.join(root, 'src/stores/messageQueue.ts'), 'utf8')
  .replace("'@/lib/messageQueue'", `'${u('src/lib/messageQueue.ts')}'`)
  .replace("'@/lib/messageQueueStorage'", `'${u('src/lib/messageQueueStorage.ts')}'`)
  .replace(/^import type .*$/gm, '')
  .replace("from 'pinia'", `from '${pinia}'`)
  .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`))

test('store: schedule, fire once, refused by the budget, then re-watched', async () => {
  const stored = new Map()
  globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }
  globalThis.window = { addEventListener: () => {} }
  const { createPinia, setActivePinia } = await import(pinia)
  setActivePinia(createPinia())
  const { useMessageQueueStore } = await import(pathToFileURL(storeFile).href)
  const store = useMessageQueueStore()
  const id = store.schedule('run-1', draft('later'), picks, AT)
  assert.deepEqual(store.get('run-1').items.map((i) => [i.id, i.watch]), [[id, { at: AT }]])
  assert.equal(store.fireWatch('run-1', id), true)
  assert.equal(store.fireWatch('run-1', id), false)
  const taken = store.takeBackgroundDue('run-1', { runEngine: 'claude', overBudget: true })
  assert.equal(taken.outcome, 'budget')
  assert.equal(store.setHeadWatch('run-1', id, 'refused', LATER), null)
  assert.equal(liveWatchAt(store.get('run-1').items[0]), LATER)
  store.unwatch('run-1', id)
  assert.deepEqual(store.get('run-1').items[0].watch, { at: null, off: 'user' })
})
