// The picks a queued message keeps from the moment it was queued (UX-172):
// read back from storage, and turned into a resume's arguments.
// Run: node --test src/lib/__tests__/queuedPicks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { resumeArgsOf, sanitizePicks } from '../queuedPicks.ts'
import { isPermissionMode } from '../engineOptions.ts'
import { editQueued, emptyQueue, enqueue, requeue, sanitizeQueue, setQueuedImages, withSteerId } from '../messageQueue.ts'

const picks = { engine: 'claude', permissionMode: 'acceptEdits', model: 'opus', effort: 'high', style: 'concise' }
const draft = (text) => ({ text, images: [], files: [] })

test('isPermissionMode: the modes the backend takes, nothing else', () => {
  for (const m of ['default', 'acceptEdits', 'bypassPermissions', 'plan', 'auto', 'dontAsk']) assert.equal(isPermissionMode(m), true, m)
  for (const m of ['', 'yolo', null, undefined, 3]) assert.equal(isPermissionMode(m), false, String(m))
})

test('sanitizePicks: keeps a full set and drops empty optional fields', () => {
  assert.deepEqual(sanitizePicks(picks), picks)
  assert.deepEqual(
    sanitizePicks({ engine: 'codex', permissionMode: 'plan', model: '', effort: undefined, style: 7, extra: 'x' }),
    { engine: 'codex', permissionMode: 'plan' },
  )
})

test('sanitizePicks: no engine or no valid mode is no picks — a mode is never guessed', () => {
  assert.equal(sanitizePicks(null), null)
  assert.equal(sanitizePicks('claude'), null)
  assert.equal(sanitizePicks({ permissionMode: 'plan' }), null)
  assert.equal(sanitizePicks({ engine: '', permissionMode: 'plan' }), null)
  assert.equal(sanitizePicks({ engine: 'claude' }), null)
  assert.equal(sanitizePicks({ engine: 'claude', permissionMode: 'loose' }), null)
})

test('resumeArgsOf: the stored picks, the style left out for a slash command', () => {
  assert.deepEqual(resumeArgsOf(picks, 'go on'), { permissionMode: 'acceptEdits', model: 'opus', effort: 'high', style: 'concise' })
  assert.deepEqual(resumeArgsOf(picks, '/compact'), { permissionMode: 'acceptEdits', model: 'opus', effort: 'high', style: undefined })
  assert.deepEqual(resumeArgsOf({ engine: 'codex', permissionMode: 'default' }, 'x'), {
    permissionMode: 'default', model: undefined, effort: undefined, style: undefined,
  })
})

test('enqueue stores the picks with the item; none given stores none', () => {
  let q = enqueue(emptyQueue(), 'm1', draft('a'), picks)
  q = enqueue(q, 'm2', draft('b'))
  assert.deepEqual(q.items[0].picks, picks)
  assert.equal('picks' in q.items[1], false)
})

test('edit, steer copy, images and requeue keep the picks', () => {
  const q = enqueue(emptyQueue(), 'm1', draft('a'), picks)
  assert.deepEqual(editQueued(q, 'm1', 'b').items[0].picks, picks)
  assert.deepEqual(withSteerId(q.items[0], 's1').picks, picks)
  assert.deepEqual(withSteerId(withSteerId(q.items[0], 's1'), undefined).picks, picks)
  assert.deepEqual(setQueuedImages(q, 'm1', [{ media_type: 'image/png', path: '/p.png' }]).items[0].picks, picks)
  assert.deepEqual(requeue(emptyQueue(), q.items[0], 'failed').items[0].picks, picks)
})

test('stored queues: picks read back; old items without picks and broken picks load as legacy items', () => {
  const q = sanitizeQueue({
    items: [
      { id: 'm1', draft: draft('a'), picks },
      { id: 'm2', draft: draft('b') },
      { id: 'm3', draft: draft('c'), picks: { engine: 'claude', permissionMode: 'whatever' } },
      { id: 'm4', draft: draft('d'), picks: 'junk', steerId: 's4' },
    ],
    hold: null,
  })
  assert.deepEqual(q.items.map((i) => i.picks ?? null), [picks, null, null, null])
  assert.equal(q.items[3].steerId, 's4')
  assert.equal(q.items.length, 4)
})
