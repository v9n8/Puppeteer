// One `client_msg_id` per composer draft: a re-sent draft keeps its id so the Host
// can answer a lost-ack re-send once instead of applying it twice; a changed or
// accepted draft gets a new id.
// Run: node --test src/lib/__tests__/controllerClientMsgId.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  DUPLICATE_REASON, IN_FLIGHT_REASON, createDraftIds, newClientMsgId, onDuplicateTurn, tagTurn, turnFingerprint,
} from '../../controller/clientMsgId.ts'
import { newSessionCmd, sendTurnCmd } from '../../controller/protocol.ts'

// The Host's rule for the id (remote/msg_claims.rs `valid_id`).
const HOST_ID_RULE = /^[A-Za-z0-9_-]{1,64}$/

const turn = (over = {}) => ({ text: 'hi', mentions: ['a.ts'], attachments: [], ...over })
const counter = () => {
  let n = 0
  return () => `id${++n}`
}

test('the same draft keeps its id across re-sends', () => {
  const ids = createDraftIds(counter())
  assert.equal(ids.idFor('run:r1', turnFingerprint(turn())), 'id1')
  assert.equal(ids.idFor('run:r1', turnFingerprint(turn())), 'id1')
})

test('a changed text, mention or attachment gets a new id', () => {
  const ids = createDraftIds(counter())
  ids.idFor('run:r1', turnFingerprint(turn()))
  assert.equal(ids.idFor('run:r1', turnFingerprint(turn({ text: 'hi!' }))), 'id2')
  assert.equal(ids.idFor('run:r1', turnFingerprint(turn({ text: 'hi!', mentions: [] }))), 'id3')
  const img = { name: 'a.png', mime: 'image/png', data_base64: 'AAAA' }
  assert.equal(ids.idFor('run:r1', turnFingerprint(turn({ text: 'hi!', mentions: [], attachments: [img] }))), 'id4')
})

test('another image with the same name and size is a new draft', () => {
  const a = { name: 'image.jpg', mime: 'image/jpeg', data_base64: 'AAAAAAAA' }
  const b = { ...a, data_base64: 'AAAABAAA' }
  assert.notEqual(turnFingerprint(turn({ attachments: [a] })), turnFingerprint(turn({ attachments: [b] })))
  assert.equal(turnFingerprint(turn({ attachments: [a] })), turnFingerprint(turn({ attachments: [{ ...a }] })))
})

test('an accepted draft drops its id, so the next draft gets a new one', () => {
  const ids = createDraftIds(counter())
  const fp = turnFingerprint(turn())
  ids.idFor('run:r1', fp)
  ids.done('run:r1', fp)
  assert.equal(ids.idFor('run:r1', fp), 'id2')
})

test('done for another draft keeps the current id', () => {
  const ids = createDraftIds(counter())
  const fp = turnFingerprint(turn())
  ids.idFor('run:r1', fp)
  ids.done('run:r1', turnFingerprint(turn({ text: 'other' })))
  ids.done('run:r2', fp)
  assert.equal(ids.idFor('run:r1', fp), 'id1')
})

test('a draft keeps its id after a detour to a new-session draft', () => {
  const ids = createDraftIds(counter())
  const a = turnFingerprint(turn())
  assert.equal(ids.idFor('run:A', a), 'id1')
  assert.equal(ids.idFor('project:p1', turnFingerprint(turn({ text: 'new' }))), 'id2')
  assert.equal(ids.idFor('run:A', a), 'id1')
})

test('the least recently used target is forgotten past the bound', () => {
  const ids = createDraftIds(counter(), 2)
  ids.idFor('run:a', 'x')
  ids.idFor('run:b', 'x')
  ids.idFor('run:a', 'x') // a is now the most recent
  ids.idFor('run:c', 'x') // evicts b
  assert.equal(ids.idFor('run:a', 'x'), 'id1')
  assert.equal(ids.idFor('run:b', 'x'), 'id4')
})

test('start_run and send_chat_message for the same draft carry the same id', () => {
  const ids = createDraftIds(counter())
  const t = turn()
  const idle = sendTurnCmd('r1', t, false)
  const busy = sendTurnCmd('r1', t, true)
  assert.equal(idle.action, 'start_run')
  assert.equal(busy.action, 'send_chat_message')
  tagTurn(ids, 'run:r1', idle, t)
  tagTurn(ids, 'run:r1', busy, t)
  assert.equal(idle.client_msg_id, 'id1')
  assert.equal(busy.client_msg_id, 'id1')
})

test('a run and a new session in the same project are separate drafts', () => {
  const ids = createDraftIds(counter())
  const t = turn()
  const run = sendTurnCmd('p1', t, false)
  const fresh = newSessionCmd('p1', t)
  tagTurn(ids, 'run:p1', run, t)
  tagTurn(ids, 'project:p1', fresh, t)
  assert.notEqual(run.client_msg_id, fresh.client_msg_id)
})

test('pastes are keyed by run and text', () => {
  const ids = createDraftIds(counter())
  assert.equal(ids.idFor('r1', 'long'), 'id1')
  assert.equal(ids.idFor('r1', 'long'), 'id1')
  assert.equal(ids.idFor('r2', 'long'), 'id2')
})

const recorder = () => {
  const calls = []
  return { calls, view: { openRun: (id) => calls.push(['open', id]), markRunning: (id) => calls.push(['running', id]) } }
}

test('a duplicate ack on the run on screen replays it and marks it running', () => {
  const { calls, view } = recorder()
  onDuplicateTurn('A', 'A', view)
  assert.deepEqual(calls, [['running', 'A'], ['open', 'A']])
})

test('a late duplicate ack after leaving the run touches nothing', () => {
  const { calls, view } = recorder()
  onDuplicateTurn('A', 'B', view)
  onDuplicateTurn('A', null, view)
  assert.deepEqual(calls, [])
})

test('the default id passes the Host rule', () => {
  for (let i = 0; i < 20; i++) assert.match(newClientMsgId(), HOST_ID_RULE)
  assert.match(createDraftIds().idFor('run:r1', 'x'), HOST_ID_RULE)
})

test('the fallback id (no crypto.randomUUID) passes the Host rule', () => {
  const real = Object.getOwnPropertyDescriptor(globalThis, 'crypto')
  Object.defineProperty(globalThis, 'crypto', { value: {}, configurable: true })
  try {
    const a = newClientMsgId()
    const b = newClientMsgId()
    assert.match(a, HOST_ID_RULE)
    assert.notEqual(a, b)
  } finally {
    Object.defineProperty(globalThis, 'crypto', real)
  }
})

test('the reasons match the Host strings', () => {
  assert.equal(DUPLICATE_REASON, 'duplicate_request')
  assert.equal(IN_FLIGHT_REASON, 'in_flight')
})
