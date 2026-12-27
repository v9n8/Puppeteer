// A Codex spawnAgent goes out as a `Task` whose input names the
// model / effort the main agent asked for and whose result names what the new
// agent runs on; the prompt's leading `[kind]` / `[kind] rework:` marker is
// copied to the description, no other prompt text. Other collab calls keep
// today's input; their result carries only a finished agent's `Verdict:` line.
// A v2 spawn (`subAgentActivity`) goes out the same way.
// A spawn from another thread is marked `nested`; every line another thread's
// item writes carries `foreign_thread`. collab-input.mjs, pure.
import assert from 'node:assert/strict'
import { activityResult, activityTaskInput, activityToolUse, activityToolUseResult, collabResult, collabTaskInput, collabToolUseResult, createForeignLines, markForeign, promptMarker } from './collab-input.mjs'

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

// A `wait` that brings back a finished agent's final message passes
// the last line naming its verdict, per thread; an agent whose message has
// none, or no message, is left out, and no other text goes along.
const waited = { ...wait, status: 'completed', agentsStates: {
  t2: { status: 'completed', message: 'Checked the SECRET diff.\nVerdict: PASS — first look\n**Verdict:** FAIL — auth test red\nagentId: t2' },
  t3: { status: 'completed', message: 'Found nothing to say.' },
  t4: { status: 'running', message: null },
  t5: { status: 'errored' },
} }
assert.deepEqual(collabToolUseResult(waited), { agents: { t2: { status: 'completed', verdict_line: '**Verdict:** FAIL — auth test red' } } })
assert.ok(!JSON.stringify(collabToolUseResult(waited)).includes('SECRET'))
assert.equal(collabToolUseResult({ ...waited, agentsStates: { t3: waited.agentsStates.t3 } }), null)
assert.equal(collabToolUseResult({ ...waited, agentsStates: undefined }), null)
// The card still shows every agent's status and message.
assert.deepEqual(collabResult({ ...waited, agentsStates: { t3: waited.agentsStates.t3, t4: waited.agentsStates.t4, t5: {} } }),
  { content: 't3: completed — Found nothing to say.\nt4: running\nt5: unknown', isError: false, useResult: null })
assert.equal(collabResult({ ...waited, status: 'failed' }).isError, true)
assert.deepEqual(collabResult(waited).useResult, collabToolUseResult(waited))

// A finished spawn: the model and effort the new agent runs on, and its thread.
assert.deepEqual(wire(collabToolUseResult({ ...spawn, status: 'completed', model: 'gpt-5-codex', reasoningEffort: 'medium', receiverThreadIds: ['t2'] })),
  { status: 'completed', resolvedModel: 'gpt-5-codex', effort: 'medium', thread: 't2' })
assert.deepEqual(wire(collabToolUseResult({ ...spawn, status: 'failed', model: '', reasoningEffort: null })), { status: 'failed' })

// A multi-agent v2 spawn (`subAgentActivity`, kind `started`) is a
// spawn card naming its task, with what the new agent runs on and its thread;
// nothing the main agent asked for (v2 does not say).
const activity = { id: 'call_7', type: 'subAgentActivity', kind: 'started', agentThreadId: 't9', agentPath: 'review_auth', model: 'gpt-6', reasoningEffort: 'high' }
assert.deepEqual(wire(activityTaskInput(activity)),
  { subagent_type: 'spawnAgent', description: 'spawnAgent · gpt-6 · review_auth', agent_path: 'review_auth', runtime: 'v2' })
assert.deepEqual(wire(activityToolUse(activity)), { name: 'Task', input: wire(activityTaskInput(activity)) })
assert.deepEqual(wire(activityToolUseResult(activity)), { status: 'completed', resolvedModel: 'gpt-6', effort: 'high', thread: 't9' })
assert.deepEqual(wire(activityResult(activity)), { content: '', isError: false, useResult: wire(activityToolUseResult(activity)) })
// An older record names no model / effort.
assert.deepEqual(wire(activityTaskInput({ ...activity, model: null, reasoningEffort: null })),
  { subagent_type: 'spawnAgent', description: 'spawnAgent · review_auth', agent_path: 'review_auth', runtime: 'v2' })
assert.deepEqual(wire(activityToolUseResult({ ...activity, model: null, reasoningEffort: null })), { status: 'completed', thread: 't9' })
// The other kinds talk to an agent already running: no card, no result.
for (const kind of ['interacted', 'interrupted', 'completed']) {
  assert.equal(activityTaskInput({ ...activity, kind }), null, kind)
  assert.equal(activityToolUse({ ...activity, kind }), null, kind)
  assert.equal(activityToolUseResult({ ...activity, kind }), null, kind)
}

// A spawn made by a sub-agent's thread is marked `nested`, so its
// card stays and the recorder skips it; the main agent's spawn is unchanged.
const own = { threadId: 'T', item: spawn }
assert.equal(markForeign(own, 'T'), spawn, 'own spawn: the same item')
assert.equal(markForeign({ item: spawn }, 'T'), spawn, 'no thread named: own')
assert.deepEqual(markForeign({ thread_id: 'T', item: spawn }, 'T'), spawn)
// Sender is not the session's thread, on a notification naming the session.
const sent = markForeign({ threadId: 'T', item: { ...spawn, senderThreadId: 't2' } }, 'T')
assert.equal(sent.nested, true)
assert.equal(collabTaskInput(sent).nested, true)
// A notification of another thread (a v2 activity has no sender).
const v2 = markForeign({ threadId: 't2', item: activity }, 'T')
assert.equal(v2.nested, true)
assert.deepEqual(wire(activityTaskInput(v2)), { ...wire(activityTaskInput(activity)), nested: true })
assert.equal(markForeign({ thread_id: 't2', item: spawn }, 'T').nested, true)
assert.equal(activity.nested, undefined, 'the item itself is not changed')
// No session thread yet: a notification naming one is foreign, a sender alone says nothing.
assert.equal(markForeign({ threadId: 't2', item: spawn }, null).nested, true)
const senderOnly = { ...spawn, senderThreadId: 't2' }
assert.equal(markForeign({ item: senderOnly }, null), senderOnly)
assert.equal(markForeign({ threadId: 'T' }, 'T'), undefined, 'no item')
// Own items carry no `nested` field on the wire.
assert.equal('nested' in collabTaskInput(spawn), false)
assert.equal('nested' in activityTaskInput(activity), false)

// Lines written while another thread's item is emitted carry
// `foreign_thread: true`; any other line is passed through as it is.
const written = []
const lines = createForeignLines((line) => written.push(line))
const plain = { type: 'assistant', message: {} }
lines.out(plain)
lines.run(false, () => lines.out(plain))
lines.run(true, () => { lines.out(plain); lines.out({ type: 'user', message: {} }) })
assert.equal(written[0], plain, 'outside run: the same line')
assert.equal(written[1], plain, 'own thread: the same line')
assert.deepEqual(written.slice(2), [{ type: 'assistant', message: {}, foreign_thread: true }, { type: 'user', message: {}, foreign_thread: true }])
assert.equal('foreign_thread' in plain, false, 'the line itself is not changed')
// A throwing emit still clears the mark.
assert.throws(() => lines.run(true, () => { throw new Error('boom') }), /boom/)
lines.out(plain)
assert.equal(written.at(-1), plain, 'cleared after a throw')

console.log(JSON.stringify({ pass: true }))
