// A steer whose answer timed out comes back as a held chip; when the backend
// says the engine took it late (`run:steer_late`), that chip goes, so it is not
// sent twice. Run: node --test src/lib/__tests__/messageQueueLateSteer.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  editQueued,
  emptyQueue,
  enqueue,
  requeue,
  sanitizeQueue,
  setQueuedImages,
  takeQueued,
  withdrawLateSteer,
  withSteerId,
} from '../messageQueue.ts'

const draft = (text) => ({ text, images: [], files: [] })

/** m1, m2 queued, then the returned steer s1 held at the head. */
function held() {
  let q = enqueue(enqueue(emptyQueue(), 'm1', draft('one')), 'm2', draft('two'))
  return requeue(q, withSteerId({ id: 'back', draft: draft('use tabs') }, 's1'), 'steer')
}

test('withdrawLateSteer: removes only the chip of that steer and clears the steer hold', () => {
  const { queue, withdrawn } = withdrawLateSteer(held(), 's1')
  assert.equal(withdrawn, true)
  assert.deepEqual(queue.items.map((i) => i.id), ['m1', 'm2'])
  assert.equal(queue.hold, null, 'the rest go out at the next good turn end again')
})

test('withdrawLateSteer: another steer id withdraws nothing', () => {
  const q = held()
  const { queue, withdrawn } = withdrawLateSteer(q, 's2')
  assert.equal(withdrawn, false)
  assert.equal(queue, q)
})

test('withdrawLateSteer: a held steer lower down goes without touching the hold', () => {
  let q = held()
  q = requeue(q, withSteerId({ id: 'back2', draft: draft('later') }, 's2'), 'steer')
  const { queue, withdrawn } = withdrawLateSteer(q, 's1')
  assert.equal(withdrawn, true)
  assert.deepEqual(queue.items.map((i) => i.id), ['back2', 'm1', 'm2'])
  assert.equal(queue.hold, 'steer')
})

test('an edited chip is the user\'s own message: not withdrawn', () => {
  const q = editQueued(held(), 'back', 'use spaces')
  assert.equal(q.items[0].steerId, undefined)
  assert.equal(withdrawLateSteer(q, 's1').withdrawn, false)
})

test('a chip already taken to send again is not withdrawn', () => {
  const { queue } = takeQueued(held(), 'back')
  assert.equal(withdrawLateSteer(queue, 's1').withdrawn, false)
})

test('a chip sent as a new steer and returned again carries the new steer id', () => {
  const { item } = takeQueued(held(), 'back')
  const back = withSteerId(item, 's9')
  assert.deepEqual(back, { id: 'back', draft: item.draft, steerId: 's9' })
  assert.deepEqual(withSteerId(item, undefined), { id: 'back', draft: item.draft })
})

test('saving its images keeps the steer id', () => {
  const q = setQueuedImages(held(), 'back', [{ media_type: 'image/png', path: '/p/a.png' }])
  assert.equal(q.items[0].steerId, 's1')
})

test('sanitizeQueue: keeps a string steer id, drops anything else', () => {
  const back = sanitizeQueue(JSON.parse(JSON.stringify(held())))
  assert.equal(back.items[0].steerId, 's1')
  assert.equal(withdrawLateSteer(back, 's1').withdrawn, true, 'a reload still withdraws')
  const raw = { items: [{ id: 'x', draft: draft('a'), steerId: 7 }, { id: 'y', draft: draft('b'), steerId: '' }], hold: null }
  assert.deepEqual(sanitizeQueue(raw).items, [{ id: 'x', draft: draft('a') }, { id: 'y', draft: draft('b') }])
})
