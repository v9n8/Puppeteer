// Unit tests for lib/permissionWindowKind.ts (what the permission window's title names).
// Run: node --test src/lib/__tests__/permissionWindowKind.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { permissionWindowKind, permissionWindowTitleKey, permissionWindowTitle } from '../permissionWindowKind.ts'

test('a question or a plan is not called a permission', () => {
  assert.equal(permissionWindowKind('AskUserQuestion'), 'question')
  assert.equal(permissionWindowKind('ExitPlanMode'), 'plan')
  assert.equal(permissionWindowKind('Bash'), 'permission')
  assert.equal(permissionWindowKind('mcp__github__create_issue'), 'permission')
})

test('nothing waiting has no kind', () => {
  assert.equal(permissionWindowKind(null), null)
  assert.equal(permissionWindowKind(undefined), null)
  assert.equal(permissionWindowKind(''), null)
})

test('each kind has its own title key', () => {
  assert.equal(permissionWindowTitleKey('question'), 'permission.window.questionTitle')
  assert.equal(permissionWindowTitleKey('plan'), 'permission.window.planTitle')
  assert.equal(permissionWindowTitleKey('permission'), 'permission.window.title')
})

test('the window title names the kind, then the session', () => {
  assert.equal(permissionWindowTitle(null), 'Puppeteer')
  assert.equal(permissionWindowTitle(null, 'Fix login'), 'Puppeteer')
  assert.equal(permissionWindowTitle('Permission'), 'Permission')
  assert.equal(permissionWindowTitle('Permission', ''), 'Permission')
  assert.equal(permissionWindowTitle('Permission', 'Fix login'), 'Permission — Fix login')
})
