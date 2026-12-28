// Unit tests for lib/skillRows.ts (engine display label).
// Run: node --test src/lib/__tests__/skillRows.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { engineLabel } from '../skillRows.ts'

test('engineLabel capitalises the engine id', () => {
  assert.equal(engineLabel('gemini'), 'Gemini')
})
