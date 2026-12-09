// Unit tests for lib/datePickerInput.ts (typed date / time fields).
// Run: node --test src/lib/__tests__/datePickerInput.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  DATE_PATTERNS, backspaceMasked, clampYmd, commitTime, dateFieldFormat, formatDateInput, inYmdRange, maskDate, maskTime,
  parseDateInput,
} from '../datePickerInput.ts'

test('the field format follows the language', () => {
  assert.equal(dateFieldFormat('vi'), 'dmy')
  assert.equal(dateFieldFormat('en'), 'ymd')
  assert.equal(DATE_PATTERNS.dmy, 'DD/MM/YYYY')
  assert.equal(DATE_PATTERNS.ymd, 'YYYY-MM-DD')
})

test('maskDate inserts separators as the digits are typed', () => {
  assert.equal(maskDate('25122026', 'dmy'), '25/12/2026')
  assert.equal(maskDate('20261225', 'ymd'), '2026-12-25')
  assert.equal(maskDate('25', 'dmy'), '25/')
  assert.equal(maskDate('2512', 'dmy'), '25/12/')
  assert.equal(maskDate('2026', 'ymd'), '2026-')
  assert.equal(maskDate('2', 'dmy'), '2')
})

test('maskDate drops anything but digits and stops at 8 digits', () => {
  assert.equal(maskDate('2a5/1x2', 'dmy'), '25/12/')
  assert.equal(maskDate('25/12/20261', 'dmy'), '25/12/2026')
  assert.equal(maskDate('', 'ymd'), '')
})

test('backspace over a separator removes the digit before it', () => {
  assert.equal(backspaceMasked('25/12/', '/'), '25/1')
  assert.equal(backspaceMasked('2026-', '-'), '202')
  assert.equal(backspaceMasked('25/1', '/'), '25/')
})

test('parseDateInput accepts real dates only', () => {
  assert.equal(parseDateInput('25/12/2026', 'dmy'), '2026-12-25')
  assert.equal(parseDateInput('2026-12-25', 'ymd'), '2026-12-25')
  assert.equal(parseDateInput('29/02/2028', 'dmy'), '2028-02-29')
  assert.equal(parseDateInput('31/02/2026', 'dmy'), null)
  assert.equal(parseDateInput('29/02/2026', 'dmy'), null)
  assert.equal(parseDateInput('25/12', 'dmy'), null)
  assert.equal(parseDateInput('25/12/2026', 'ymd'), null)
  assert.equal(parseDateInput('2026-13-01', 'ymd'), null)
  assert.equal(parseDateInput('00/12/2026', 'dmy'), null)
})

test('formatDateInput shows the stored value in the field format', () => {
  assert.equal(formatDateInput('2026-12-25', 'dmy'), '25/12/2026')
  assert.equal(formatDateInput('2026-12-25', 'ymd'), '2026-12-25')
  assert.equal(formatDateInput('', 'dmy'), '')
})

test('inYmdRange is inclusive and open when a bound is missing', () => {
  assert.equal(inYmdRange('2026-12-25', '2026-12-25', '2026-12-25'), true)
  assert.equal(inYmdRange('2026-12-24', '2026-12-25'), false)
  assert.equal(inYmdRange('2026-12-26', undefined, '2026-12-25'), false)
  assert.equal(inYmdRange('2026-12-26'), true)
})

test('clampYmd stops at the bounds and keeps a date inside them', () => {
  assert.equal(clampYmd('2026-12-24', '2026-12-25', '2026-12-31'), '2026-12-25')
  assert.equal(clampYmd('2027-01-07', '2026-12-25', '2026-12-31'), '2026-12-31')
  assert.equal(clampYmd('2026-12-28', '2026-12-25', '2026-12-31'), '2026-12-28')
  assert.equal(clampYmd('2026-12-24'), '2026-12-24')
  assert.equal(clampYmd('2026-12-24', undefined, '2026-12-20'), '2026-12-20')
})

test('maskTime inserts the colon and pads a one-digit hour', () => {
  assert.equal(maskTime('2001'), '20:01')
  assert.equal(maskTime('9'), '09:')
  assert.equal(maskTime('930'), '09:30')
  assert.equal(maskTime('20'), '20:')
  assert.equal(maskTime('2'), '2')
  assert.equal(maskTime('2a0:0x1'), '20:01')
  assert.equal(maskTime('200145'), '20:01')
})

test('backspace over the colon removes the hour digit before it', () => {
  assert.equal(backspaceMasked('20:', ':'), '2')
})

test('commitTime completes partial times and rejects impossible ones', () => {
  assert.deepEqual(commitTime('20'), { ok: true, value: '20:00' })
  assert.deepEqual(commitTime('09:'), { ok: true, value: '09:00' })
  assert.deepEqual(commitTime('20:01'), { ok: true, value: '20:01' })
  assert.deepEqual(commitTime(''), { ok: true, value: '' })
  assert.deepEqual(commitTime('2560'), { ok: false })
  assert.deepEqual(commitTime('24:00'), { ok: false })
  assert.deepEqual(commitTime('12:60'), { ok: false })
})
