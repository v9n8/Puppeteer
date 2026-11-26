// Unit tests for lib/toolStyle.ts (the look of a tool row in the chat, CA-07):
// the icon shape tells tools apart, the colour is the same for every tool.
// Run: node --test src/lib/__tests__/toolStyle.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { toolStyle } from '../toolStyle.ts'

const NAMES = [
  'Bash', 'Edit', 'Write', 'Read', 'Grep', 'WebFetch', 'TodoWrite', 'Task',
  'AskUserQuestion', 'ToolSearch', 'ExitPlanMode', 'mcp__x__y', 'Agent', 'SomethingNew',
]
const PALETTE = /emerald|fuchsia|teal|blue|cyan|indigo|rose|sky|violet|amber/

test('every tool gets the same neutral colours', () => {
  const first = toolStyle(NAMES[0])
  for (const name of NAMES) {
    const s = toolStyle(name)
    assert.equal(s.iconClass, first.iconClass, name)
    assert.equal(s.nameClass, first.nameClass, name)
    assert.equal(s.barClass, first.barClass, name)
    assert.doesNotMatch(`${s.iconClass} ${s.nameClass} ${s.barClass}`, PALETTE, name)
  }
})

test('the icon still tells tool kinds apart', () => {
  assert.notEqual(toolStyle('Write').iconName, toolStyle('Edit').iconName)
  assert.equal(toolStyle('Bash').iconName, 'Terminal')
  assert.equal(toolStyle('mcp__github__get_issue').iconName, 'Server')
  assert.equal(toolStyle('Agent').iconName, toolStyle('Task').iconName)
  assert.equal(toolStyle('SomethingNew').iconName, 'Wrench')
  assert.equal(toolStyle('').iconName, 'Wrench')
})
