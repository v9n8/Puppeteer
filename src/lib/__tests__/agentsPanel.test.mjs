// Unit tests for lib/agentsPanel.ts (UX-109): when a session shows the agents panel.
// Run: node --test src/lib/__tests__/agentsPanel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { agentsPanelVisible } from '../agentsPanel.ts'

test('the panel is hidden while the conductor panel feature is off', () => {
  assert.equal(agentsPanelVisible({ gateOn: false, workerCount: 0 }), false)
  assert.equal(agentsPanelVisible({ gateOn: false, workerCount: 3 }), false)
})

test('a session without workers has no panel', () => {
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 0 }), false)
})

test('a session with at least one worker shows the panel', () => {
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 1 }), true)
  assert.equal(agentsPanelVisible({ gateOn: true, workerCount: 5 }), true)
})
