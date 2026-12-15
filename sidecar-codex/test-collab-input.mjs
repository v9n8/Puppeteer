// QO-AC82: a Codex spawnAgent goes out as a `Task` whose input names the
// model / effort the main agent asked for and whose result names what the new
// agent runs on; the prompt's leading `[kind]` / `[kind] rework:` marker is
// copied to the description, no other prompt text. Other collab calls keep
// today's input and carry no result for the recorder. collab-input.mjs, pure.
import assert from 'node:assert/strict'
import { collabTaskInput, collabToolUseResult, promptMarker } from './collab-input.mjs'

// What goes out on stdout: undefined fields are dropped.
const wire = (value) => JSON.parse(JSON.stringify(value))
const spawn = { id: 'k1', type: 'collabAgentToolCall', tool: 'spawnAgent', status: 'inProgress', senderThreadId: 'T', receiverThreadIds: [], prompt: '[review] Check the auth diff for SECRET bugs', model: 'gpt-5', reasoningEffort: 'high', agentsStates: {} }

// A spawn names what the agent asked for, and the kind of its prompt.
assert.deepEqual(wire(collabTaskInput(spawn)), {
  subagent_type: 'spawnAgent',
  description: '[review] spawnAgent · gpt-5',
  prompt: '[review] Check the auth diff for SECRET bugs',
  model: 'gpt-5',
  effort: 'high',
})
assert.ok(!collabTaskInput(spawn).description.includes('SECRET'), 'no prompt text past the marker')

// Nothing named (v1 sends "" for the model, v2 null): no model / effort, no marker.
assert.deepEqual(wire(collabTaskInput({ ...spawn, prompt: 'Look around', model: '', reasoningEffort: null })),
  { subagent_type: 'spawnAgent', description: 'spawnAgent', prompt: 'Look around' })

// The rework marker, in any spacing or case, comes out in one form.
assert.equal(collabTaskInput({ ...spawn, prompt: '  [implement]  Rework : fix the red test' }).description, '[implement] rework: spawnAgent · gpt-5')
for (const [prompt, marker] of [
  ['[plan] split the work', '[plan]'],
  ['[implement] rework: again', '[implement] rework:'],
  ['[docs]rework:x', '[docs] rework:'],
  ['Please [review] this', ''],
  ['[] empty', ''],
  ['[not a kind] x', ''],
  [`[${'k'.repeat(40)}] too long`, ''],
  [null, ''],
  [undefined, ''],
]) {
  assert.equal(promptMarker(prompt), marker, String(prompt))
}

// Other collab calls: today's input, no routing fields, no result.
const wait = { ...spawn, id: 'k2', tool: 'wait', receiverThreadIds: ['t2', 't3'], prompt: null, model: null, reasoningEffort: null }
assert.deepEqual(wire(collabTaskInput(wait)), { subagent_type: 'wait', description: 'wait · t2, t3' })
assert.deepEqual(wire(collabTaskInput({ ...wait, tool: 'sendInput', prompt: '[review] more', model: 'gpt-5' })),
  { subagent_type: 'sendInput', description: 'sendInput · gpt-5 · t2, t3', prompt: '[review] more' })
assert.equal(collabToolUseResult(wait), null)
assert.equal(collabToolUseResult({ ...wait, tool: 'sendInput' }), null)

// A finished spawn: the model and effort the new agent runs on.
assert.deepEqual(wire(collabToolUseResult({ ...spawn, status: 'completed', model: 'gpt-5-codex', reasoningEffort: 'medium', receiverThreadIds: ['t2'] })),
  { status: 'completed', resolvedModel: 'gpt-5-codex', effort: 'medium' })
assert.deepEqual(wire(collabToolUseResult({ ...spawn, status: 'failed', model: '', reasoningEffort: null })), { status: 'failed' })

console.log(JSON.stringify({ pass: true }))
