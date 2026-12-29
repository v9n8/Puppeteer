// Unit tests for lib/agentWait.ts (the Queue waits for background subagents,
// BG-05): which tasks hold it, when Enter queues, and when a chip goes out.
// Run: node --test src/lib/__tests__/agentWait.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  AGENT_WAIT_GRACE_MS, agentWaitGraceDue, agentWaitStep, queuesOnEnter, runningAgentCount, waitsOnAgents,
} from '../agentWait.ts'

const task = (taskType, subagentType = null) => ({ taskId: `${taskType}-${subagentType}`, taskType, description: '', subagentType })
const agent = task('local_agent', 'g-qa')
const mainSession = task('local_agent', 'main-session')
const bash = task('local_bash')
const busy = (...tasks) => ({ turnDone: false, tasks })
const done = (...tasks) => ({ turnDone: true, tasks })

/** Feeds snapshots in order from `state`, as the composer's watcher does; returns the last state and every drain. */
function walk(snapshots, { status = 'running', state = 'none' } = {}) {
  let prev = snapshots[0]
  const drains = []
  for (const next of snapshots.slice(1)) {
    const step = agentWaitStep(state, status, prev, next)
    state = step.state
    drains.push(step.drain)
    prev = next
  }
  return { state, drains }
}

test('only subagents count, a backgrounded main session included', () => {
  assert.equal(runningAgentCount(done(agent, mainSession, bash, task('monitor'), task('terminal'), task('local_workflow'))), 2)
  assert.equal(runningAgentCount(done(bash)), 0)
  // A partial snapshot (no tasks) and none at all have no agents.
  assert.equal(runningAgentCount({ turnDone: true }), 0)
  assert.equal(runningAgentCount(null), 0)
})

test('waitsOnAgents: a live session whose turn is over with a subagent left', () => {
  assert.equal(waitsOnAgents('running', done(agent)), true)
  assert.equal(waitsOnAgents('running', done(bash)), false)
  assert.equal(waitsOnAgents('running', busy(agent)), false)
  assert.equal(waitsOnAgents('done', done(agent)), false)
  assert.equal(waitsOnAgents(undefined, done(agent)), false)
})

test('Enter queues while a turn runs or subagents outlive it; with only other tasks left it sends', () => {
  assert.equal(queuesOnEnter('running', busy()), true)
  assert.equal(queuesOnEnter('running', null), true)
  assert.equal(queuesOnEnter('running', done(agent, bash)), true)
  assert.equal(queuesOnEnter('running', done(bash)), false)
  assert.equal(queuesOnEnter('running', done()), false)
  assert.equal(queuesOnEnter('done', done(agent)), false)
})

test('Enter queues in the idle window too: the last subagent ended and its wake turn has not started', () => {
  assert.equal(queuesOnEnter('running', done(), 'idle'), true)
  assert.equal(queuesOnEnter('running', done(bash), 'idle'), true)
  assert.equal(queuesOnEnter('running', done(bash), 'none'), false)
  assert.equal(queuesOnEnter('running', done(bash)), false)
  assert.equal(queuesOnEnter('done', done(), 'idle'), false)
})

test('a turn end with a subagent left sends nothing and waits', () => {
  assert.deepEqual(walk([busy(agent), done(agent)]), { state: 'agents', drains: [false] })
  assert.deepEqual(walk([busy(), done(agent, bash)]), { state: 'agents', drains: [false] })
})

test('a turn end with only other background tasks left sends, once', () => {
  assert.deepEqual(walk([busy(bash), done(bash)]), { state: 'none', drains: [true] })
  assert.deepEqual(walk([busy(), done()]), { state: 'none', drains: [true] })
  // A Codex session reports terminals only: never held.
  assert.deepEqual(walk([busy(task('terminal')), done(task('terminal'))]), { state: 'none', drains: [true] })
})

test('the last subagent ending with no turn running sends nothing', () => {
  assert.deepEqual(walk([busy(agent), done(agent), done()]), { state: 'idle', drains: [false, false] })
  assert.deepEqual(walk([busy(agent, bash), done(agent, bash), done(bash)]), { state: 'idle', drains: [false, false] })
})

test('the wake turn after the last subagent sends at its end, exactly once', () => {
  const r = walk([busy(agent), done(agent), done(bash), busy(bash), done(bash), done(bash)])
  assert.deepEqual(r, { state: 'none', drains: [false, false, false, true, false] })
  // The wake turn starts before the snapshot without the agent (the other order).
  const reverse = walk([busy(agent), done(agent), busy(bash), done(bash)])
  assert.deepEqual(reverse, { state: 'none', drains: [false, false, true] })
})

test('a wake turn that leaves a new subagent waits again', () => {
  const r = walk([busy(agent), done(agent), done(), busy(), done(agent)])
  assert.deepEqual(r, { state: 'agents', drains: [false, false, false, false] })
  // And that one's end, then the next wake turn, sends.
  assert.deepEqual(walk([done(agent), done(), busy(), done()], { state: 'agents' }), { state: 'none', drains: [false, false, true] })
})

test('a new subagent while idle waits again', () => {
  assert.deepEqual(walk([done(), done(agent)], { state: 'idle' }), { state: 'agents', drains: [false] })
})

test('no wake turn: the backend closes the input or the session ends, and the due path sends', () => {
  // The backend took the input at its close: the snapshot is no longer turnDone.
  assert.deepEqual(walk([done(), busy()], { state: 'idle' }), { state: 'none', drains: [false] })
  assert.deepEqual(agentWaitStep('idle', 'done', done(), done()), { state: 'none', drain: false })
  assert.deepEqual(agentWaitStep('agents', 'done', done(agent), done(agent)), { state: 'none', drain: false })
})

test('the fallback sends only while still idle with the session open and no subagent', () => {
  assert.ok(AGENT_WAIT_GRACE_MS > 3000, 'longer than the backend close grace')
  assert.equal(agentWaitGraceDue('idle', 'running', done(bash)), true)
  assert.equal(agentWaitGraceDue('idle', 'running', done()), true)
  assert.equal(agentWaitGraceDue('idle', 'running', busy()), false)
  assert.equal(agentWaitGraceDue('idle', 'running', done(agent)), false)
  assert.equal(agentWaitGraceDue('idle', 'done', done()), false)
  assert.equal(agentWaitGraceDue('agents', 'running', done()), false)
  assert.equal(agentWaitGraceDue('none', 'running', done()), false)
})

// A session opened (mount, run switch, reload) while its subagents run: the
// first snapshot (`prev` null) waits on them, but never sends on its own.
test('a session opened while subagents run waits on them, and sends nothing then', () => {
  assert.deepEqual(walk([null, done(agent)]), { state: 'agents', drains: [false] })
  assert.deepEqual(walk([null, done(mainSession, bash)]), { state: 'agents', drains: [false] })
  // No subagent left, or a turn running: as before, no wait and no send.
  assert.deepEqual(walk([null, done()]), { state: 'none', drains: [false] })
  assert.deepEqual(walk([null, done(bash)]), { state: 'none', drains: [false] })
  assert.deepEqual(walk([null, busy(agent)]), { state: 'none', drains: [false] })
  assert.deepEqual(agentWaitStep('none', 'done', null, done(agent)), { state: 'none', drain: false })
})

test('after opening mid-wait, the last subagent ending arms the fallback; a wake turn end sends once', () => {
  const idle = walk([null, done(agent), done()])
  assert.deepEqual(idle, { state: 'idle', drains: [false, false] })
  assert.equal(agentWaitGraceDue(idle.state, 'running', done()), true)
  const wake = walk([null, done(agent, bash), busy(bash), done(bash)])
  assert.deepEqual(wake, { state: 'none', drains: [false, false, true] })
})
