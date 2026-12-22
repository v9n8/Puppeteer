// lib/sqliteView.ts: the SQLite renderer's paging and cell display, and how
// it reads the backend's errors (sqlite_schema / sqlite_rows).
// Run: node --test src/lib/__tests__/sqliteView.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { SQLITE_PAGE, NAME_MAX, pageRange, nextOffset, prevOffset, cellView, openError, shortName, rowsError } from '../sqliteView.ts'

test('pageRange: 1-based rows shown, 0–0 for an empty page', () => {
  assert.equal(SQLITE_PAGE, 100)
  assert.deepEqual(pageRange(0, 100), { from: 1, to: 100 })
  assert.deepEqual(pageRange(100, 100), { from: 101, to: 200 })
  assert.deepEqual(pageRange(200, 50), { from: 201, to: 250 })
  assert.deepEqual(pageRange(0, 1), { from: 1, to: 1 })
  assert.deepEqual(pageRange(0, 0), { from: 0, to: 0 })
  assert.deepEqual(pageRange(300, 0), { from: 0, to: 0 })
})

test('next and previous offsets', () => {
  assert.equal(nextOffset(0, 100, true), 100)
  assert.equal(nextOffset(100, 37, true), 137, 'a page cut by the reply size goes on after its last row')
  assert.equal(nextOffset(0, 100, false), null)
  assert.equal(nextOffset(0, 0, true), null, 'no rows: no next page')
  assert.equal(prevOffset(0), null)
  assert.equal(prevOffset(100), 0)
  assert.equal(prevOffset(250), 150)
  assert.equal(prevOffset(37), 0)
})

test('cellView keeps NULL apart from empty text', () => {
  assert.deepEqual(cellView({ t: 'null' }), { kind: 'null', text: 'NULL', cut: false })
  assert.deepEqual(cellView({ t: 'text', v: '', cut: false }), { kind: 'value', text: '', cut: false })
  assert.deepEqual(cellView({ t: 'text', v: 'abc', cut: true }), { kind: 'value', text: 'abc', cut: true })
  assert.deepEqual(cellView({ t: 'int', v: '9007199254740993' }), { kind: 'value', text: '9007199254740993', cut: false })
  assert.deepEqual(cellView({ t: 'real', v: 'inf' }), { kind: 'value', text: 'inf', cut: false })
  assert.deepEqual(cellView({ t: 'blob', n: 3 }), { kind: 'blob', text: '', cut: false, n: 3 })
})

test('openError: not_sqlite is the fallback screen alone; our codes get their own key; others keep their reason', () => {
  assert.deepEqual(openError('not_sqlite'), { key: 'notSqlite', reason: '' })
  assert.deepEqual(openError(new Error('not_sqlite')), { key: 'notSqlite', reason: '' })
  assert.deepEqual(openError('file_changed'), { key: 'fileChanged', reason: '' })
  assert.deepEqual(openError('open_failed: database is locked'), { key: 'openFailed', reason: 'database is locked' })
  assert.deepEqual(openError('Refusing to read a file outside the project'), { key: 'openFailed', reason: 'Refusing to read a file outside the project' })
})

test('shortName cuts long names with … and keeps short ones whole', () => {
  assert.equal(NAME_MAX, 200)
  assert.equal(shortName('events'), 'events')
  assert.equal(shortName('x'.repeat(200)), 'x'.repeat(200))
  assert.equal(shortName('x'.repeat(201)), `${'x'.repeat(200)}…`)
  assert.equal(shortName('y'.repeat(1_000_000)).length, 201)
  // An emoji straddling the cut is dropped whole, not split into a lone surrogate.
  assert.equal(shortName(`${'a'.repeat(199)}😀tail`), `${'a'.repeat(199)}…`)
})

test('rowsError: a table that failed to read gets its own wording, not "cannot open"', () => {
  assert.deepEqual(rowsError('timeout'), { key: 'rowsTimeout', reason: '' })
  assert.deepEqual(rowsError('unknown_table'), { key: 'unknownTable', reason: '' })
  assert.deepEqual(rowsError('open_failed: no such table: gone'), { key: 'rowsFailed', reason: 'no such table: gone' })
  assert.deepEqual(rowsError(new Error('file_changed')), { key: 'fileChanged', reason: '' })
  assert.deepEqual(rowsError('not_sqlite'), { key: 'notSqlite', reason: '' })
})
