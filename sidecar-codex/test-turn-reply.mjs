// QO-AC103: a Codex turn's `result` carries the last reply of the session's own
// thread, as Claude's SDK does, so a worker's `Verification:` line reaches the
// app; a sub-agent's message never does. turn-reply.mjs, pure.
import assert from 'node:assert/strict'
import { createTurnReply } from './turn-reply.mjs'

const message = (text, extra = {}) => ({ id: 'a', type: 'agentMessage', text, phase: 'final_answer', ...extra })
const ended = (reply) => {
  const result = { type: 'result', subtype: 'success' }
  reply.into(result)
  return result
}

const reply = createTurnReply()
// The last own message wins; the item is handed back unchanged.
const first = message('Working on it.', { phase: 'commentary' })
assert.equal(reply.note(first, true), first)
reply.note(message('Done.\nVerification: FAIL — 2 tests red'), true)
// A sub-agent's later message, other item types and empty text change nothing.
reply.note(message('Verdict: PASS'), false)
reply.note({ id: 'c', type: 'commandExecution', command: 'ls' }, true)
reply.note(message('  '), true)
reply.note(null, true)
assert.equal(ended(reply).result, 'Done.\nVerification: FAIL — 2 tests red')

// Taken once: the next turn without a reply sends none.
assert.equal('result' in ended(reply), false)

// Only a sub-agent spoke: no reply.
reply.note(message('Verification: PASS'), false)
assert.equal('result' in ended(reply), false)

// A held turn (verify round) is not taken: the round's reply replaces it, and
// a round with no reply keeps the first one's.
reply.note(message('Changed a.ts.'), true)
reply.note(message('Ran the tests.\nVerification: PASS'), true)
assert.equal(ended(reply).result, 'Ran the tests.\nVerification: PASS')
reply.note(message('Changed b.ts.'), true)
assert.equal(ended(reply).result, 'Changed b.ts.')

console.log(JSON.stringify({ pass: true }))
