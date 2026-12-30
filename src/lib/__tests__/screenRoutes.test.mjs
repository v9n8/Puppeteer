// Unit tests for lib/screenRoutes.ts (the address of the Notes screen).
// Run: node --test src/lib/__tests__/screenRoutes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { notesPath, parseItemQuery } from '../screenRoutes.ts'

test('paths: empty parameters are left out', () => {
  assert.equal(notesPath(), '/notes')
  assert.equal(notesPath({ id: '', projectId: null }), '/notes')
})

test('paths: parameters become the query', () => {
  assert.equal(notesPath({ id: 'n1' }), '/notes?id=n1')
  assert.equal(notesPath({ projectId: 'p1', id: 'n1' }), '/notes?project=p1&id=n1')
})

test('notes paths: the scope comes first and Regular is left out', () => {
  assert.equal(notesPath({ scope: 'regular', id: 'n1' }), '/notes?id=n1')
  assert.equal(notesPath({ scope: 'all' }), '/notes?scope=all')
  assert.equal(notesPath({ scope: 'secret', projectId: 'P', id: 'X' }), '/notes?scope=secret&project=P&id=X')
})

test('parse: reads a query back, unknown or empty values become null', () => {
  assert.deepEqual(parseItemQuery({ project: 'p1', id: ['n1', 'x'] }), { projectId: 'p1', id: 'n1' })
  assert.deepEqual(parseItemQuery({ project: '', id: 5 }), { projectId: null, id: null })
  assert.deepEqual(parseItemQuery({ id: 'n1', add: '1' }), { projectId: null, id: 'n1' })
})

test('parse undoes build', () => {
  const url = new URL(notesPath({ projectId: 'p1', id: 'n1' }), 'http://x')
  assert.deepEqual(parseItemQuery(Object.fromEntries(url.searchParams)), { projectId: 'p1', id: 'n1' })
})
