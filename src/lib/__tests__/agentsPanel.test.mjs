// Unit tests for lib/agentsPanel.ts (UX-109, UX-111, UX-119): when a session shows the
// agents panel and its worker section, and where the panel goes once it has its own window.
// Run: node --test src/lib/__tests__/agentsPanel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { agentsPanelPlace, agentsPanelVisible, dockedPanelStep, workerSectionVisible } from '../agentsPanel.ts'

test('the worker section needs the conductor panel feature and a worker', () => {
  assert.equal(workerSectionVisible({ gateOn: false, workerCount: 3 }), false)
  assert.equal(workerSectionVisible({ gateOn: true, workerCount: 0 }), false)
  assert.equal(workerSectionVisible({ gateOn: true, workerCount: 1 }), true)
})

test('a session without workers or sub-agents has no panel', () => {
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 0, subagentCount: 0 }), false)
  assert.equal(agentsPanelVisible({ gateOn: false, workerCount: 0, subagentCount: 0 }), false)
})

test('workers show the panel only while the conductor panel feature is on', () => {
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 1, subagentCount: 0 }), true)
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 5, subagentCount: 0 }), true)
  assert.equal(agentsPanelVisible({ gateOn: false, workerCount: 3, subagentCount: 0 }), false)
})

test('a sub-agent shows the panel whatever the conductor feature says', () => {
  assert.equal(agentsPanelVisible({ gateOn: false, workerCount: 0, subagentCount: 1 }), true)
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 0, subagentCount: 2 }), true)
})

test('the agents window shows the panel alone, even before there is an agent', () => {
  assert.equal(agentsPanelPlace({ visible: false, isAgentsWindow: true, detached: true }), 'window')
  assert.equal(agentsPanelPlace({ visible: true, isAgentsWindow: true, detached: true }), 'window')
})

// UX-120: the session keeps a stand-in that brings the agents window forward, not the list itself.
test('a session whose panel has its own window shows a stand-in beside the session', () => {
  assert.equal(agentsPanelPlace({ visible: true, isAgentsWindow: false, detached: true }), 'away')
  assert.equal(agentsPanelPlace({ visible: false, isAgentsWindow: false, detached: true }), 'none')
  assert.equal(agentsPanelPlace({ visible: true, isAgentsWindow: false, detached: false }), 'side')
  assert.equal(agentsPanelPlace({ visible: false, isAgentsWindow: false, detached: false }), 'none')
})

// UX-121: "Back to main window" in the agents window opens the panel of that run in the main window.
test('the panel opens once the screen shows the run whose agents window came back', () => {
  assert.deepEqual(dockedPanelStep('r1', 'r1'), { open: true, pending: null })
  assert.deepEqual(dockedPanelStep('r1', 'r2'), { open: false, pending: null }, 'the screen went to another run: nothing waits')
  assert.deepEqual(dockedPanelStep(null, 'r1'), { open: false, pending: null })
  assert.deepEqual(dockedPanelStep('r1', null), { open: false, pending: 'r1' }, 'no run on screen yet: it keeps waiting')
})
