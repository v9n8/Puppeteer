// Unit tests for scripts/i18n-parity.mjs (en and vi hold the same keys and placeholders).
// Run: node --test src/lib/__tests__/i18nParity.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { compareLocales, placeholders } from '../../../scripts/i18n-parity.mjs'

const map = (entries) => new Map(Object.entries(entries))

test('reports a key that only one locale has', () => {
  const diff = compareLocales(map({ 'a.x': 'X', 'a.y': 'Y' }), map({ 'a.y': 'Y', 'a.z': 'Z' }))
  assert.deepEqual(diff.onlyA, ['a.x'])
  assert.deepEqual(diff.onlyB, ['a.z'])
  assert.deepEqual(diff.placeholderDiff, [])
})

test('reports a key whose named placeholders differ', () => {
  const diff = compareLocales(map({ greet: 'Hi {name}' }), map({ greet: 'Chào' }))
  assert.deepEqual(diff.placeholderDiff, ['greet'])
})

test('does not compare plural branch counts', () => {
  const en = map({ items: '{n} item | {n} items', pair: 'a | b' })
  const vi = map({ items: '{n} mục', pair: 'a' })
  assert.deepEqual(compareLocales(en, vi), { onlyA: [], onlyB: [], placeholderDiff: [] })
})

test('a quoted literal is not a placeholder; spaces inside braces do not matter', () => {
  assert.deepEqual(placeholders("mention files with {'@'}"), [])
  assert.deepEqual(placeholders('Hi { name }, {count} {name}'), ['count', 'name'])
  const diff = compareLocales(map({ k: 'Hi {name}' }), map({ k: 'Chào { name } {\'@\'}' }))
  assert.deepEqual(diff.placeholderDiff, [])
})
