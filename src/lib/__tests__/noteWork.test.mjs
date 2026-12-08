// Unit tests for lib/noteWork.ts (the work fields of a note: deadline, priority, status).
// Run: node --test src/lib/__tests__/noteWork.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  EMPTY_WORK,
  NOTE_PRIORITIES,
  NOTE_STATUSES,
  isValidHm,
  isValidYmd,
  normalizeTime,
  patchFor,
  workFields,
} from '../noteWork.ts'

test('the enumerations match the backend CHECKs', () => {
  assert.deepEqual([...NOTE_STATUSES], ['todo', 'in_progress', 'done'])
  assert.deepEqual([...NOTE_PRIORITIES], [1, 2, 3])
  assert.deepEqual({ ...EMPTY_WORK }, { due_date: null, due_time: null, priority: null, status: null })
  assert.ok(Object.isFrozen(EMPTY_WORK))
})

test('normalizeTime accepts H:mm and HH:mm, rejects the rest', () => {
  assert.equal(normalizeTime('9:05'), '09:05')
  assert.equal(normalizeTime('09:05'), '09:05')
  assert.equal(normalizeTime(' 9:05 '), '09:05')
  assert.equal(normalizeTime('0:00'), '00:00')
  assert.equal(normalizeTime('23:59'), '23:59')
  assert.equal(normalizeTime('25:00'), null)
  assert.equal(normalizeTime('24:00'), null)
  assert.equal(normalizeTime('12:60'), null)
  assert.equal(normalizeTime('abc'), null)
  assert.equal(normalizeTime(''), null)
  assert.equal(normalizeTime('9:5'), null)
  assert.equal(normalizeTime('905'), null)
  assert.equal(normalizeTime('009:05'), null)
  assert.equal(normalizeTime('9:05:00'), null)
  assert.equal(normalizeTime('-1:05'), null)
})

test('isValidYmd needs the exact form and a real calendar day', () => {
  assert.equal(isValidYmd('2026-12-10'), true)
  assert.equal(isValidYmd('2028-02-29'), true)
  assert.equal(isValidYmd('2026-02-29'), false)
  assert.equal(isValidYmd('2026-02-30'), false)
  assert.equal(isValidYmd('2026-13-01'), false)
  assert.equal(isValidYmd('2026-00-10'), false)
  assert.equal(isValidYmd('2026-12-00'), false)
  assert.equal(isValidYmd('2026-12-1'), false)
  assert.equal(isValidYmd('10/12/2026'), false)
  assert.equal(isValidYmd('2026-12-10T00:00'), false)
  assert.equal(isValidYmd(''), false)
})

test('isValidHm is strict HH:mm', () => {
  for (const ok of ['00:00', '09:05', '12:30', '23:59']) assert.equal(isValidHm(ok), true, ok)
  for (const bad of ['9:05', '24:00', '12:60', '1230', '12:3', '', 'ab:cd', ' 12:30']) {
    assert.equal(isValidHm(bad), false, bad)
  }
})

test('workFields fills missing or undefined fields with null', () => {
  assert.deepEqual(workFields(null), EMPTY_WORK)
  assert.deepEqual(workFields(undefined), EMPTY_WORK)
  assert.deepEqual(workFields({}), EMPTY_WORK)
  assert.deepEqual(workFields({ due_date: '2026-12-10', priority: 2, status: undefined }), {
    due_date: '2026-12-10',
    due_time: null,
    priority: 2,
    status: null,
  })
  // Extra keys of the source object are dropped.
  const note = { id: 'n1', title: 'T', due_date: '2026-12-10', due_time: '17:30', priority: 1, status: 'todo' }
  assert.deepEqual(workFields(note), { due_date: '2026-12-10', due_time: '17:30', priority: 1, status: 'todo' })
})

test('patchFor holds only the changed keys', () => {
  const before = { due_date: '2026-12-10', due_time: '17:30', priority: 1, status: 'todo' }
  assert.deepEqual(patchFor(before, { ...before }), {})
  assert.deepEqual(patchFor(before, { ...before, status: 'done' }), { status: 'done' })
  assert.deepEqual(patchFor(before, { ...before, priority: null }), { priority: null })
  assert.deepEqual(patchFor(before, { ...before, due_time: null }), { due_time: null })
  assert.deepEqual(patchFor(before, { ...before, due_date: '2026-12-11' }), { due_date: '2026-12-11' })
})

test('patchFor clears the time whenever the date is cleared', () => {
  const before = { due_date: '2026-12-10', due_time: '17:30', priority: null, status: null }
  assert.deepEqual(patchFor(before, { ...before, due_date: null }), { due_date: null, due_time: null })
  assert.deepEqual(patchFor(before, { ...before, due_date: null, due_time: null }), { due_date: null, due_time: null })
  const dateOnly = { ...before, due_time: null }
  assert.deepEqual(patchFor(dateOnly, { ...dateOnly, due_date: null }), { due_date: null, due_time: null })
})

test('patchFor from EMPTY_WORK gives the fields to set on a new note', () => {
  assert.deepEqual(patchFor(EMPTY_WORK, EMPTY_WORK), {})
  assert.deepEqual(
    patchFor(EMPTY_WORK, { due_date: '2026-12-10', due_time: '09:00', priority: 3, status: 'in_progress' }),
    { due_date: '2026-12-10', due_time: '09:00', priority: 3, status: 'in_progress' },
  )
})
