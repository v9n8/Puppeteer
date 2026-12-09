// Unit tests for lib/runAccountLabel.ts (engine-aware run account label).
// Run: node --test src/lib/__tests__/runAccountLabel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { engineAccountLabel } from '../runAccountLabel.ts'

const claude = [{ id: 'a1', label: 'Work' }]
const codex = [{ id: 'c1', label: 'Codex Work' }]
const label = (engine, a, c) => engineAccountLabel(engine, a, c, claude, codex)

test('claude run: known account shows its label', () => {
  assert.equal(label('claude', 'a1', null), 'Work')
})
test('claude run: null, legacy (undefined) or deleted account shows nothing', () => {
  assert.equal(label('claude', null, null), '')
  assert.equal(label('claude', undefined, undefined), '')
  assert.equal(label('claude', 'gone', null), '')
})
test('codex run: known account shows its label', () => {
  assert.equal(label('codex', null, 'c1'), 'Codex Work')
})
test('codex run: null or deleted account shows nothing', () => {
  assert.equal(label('codex', null, null), '')
  assert.equal(label('codex', null, 'gone'), '')
})
test('an engine never reads the other engine account column', () => {
  assert.equal(label('claude', null, 'c1'), '')
  assert.equal(label('codex', 'a1', null), '')
  assert.equal(label('claude', 'c1', null), '')
})
test('unknown engine shows nothing', () => {
  assert.equal(label('other', 'a1', 'c1'), '')
})
