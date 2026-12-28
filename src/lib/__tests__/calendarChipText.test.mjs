// Unit tests for the readable text colour on calendar account colours (lib/calendar.ts).
// Run: node --test src/lib/__tests__/calendarChipText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ACCOUNT_COLORS, contrastRatio, readableTextOn } from '../calendar.ts'

test('text on every account colour reaches 4.5:1', () => {
  for (const c of ACCOUNT_COLORS) {
    const ratio = contrastRatio(readableTextOn(c), c)
    assert.ok(ratio >= 4.5, `${c}: ${ratio.toFixed(2)}`)
  }
})

test('contrast ratio follows WCAG 2.x', () => {
  assert.ok(Math.abs(contrastRatio('#ffffff', '#000000') - 21) < 0.01)
  assert.ok(Math.abs(contrastRatio('#ffffff', '#6366f1') - 4.47) < 0.01)
  assert.equal(contrastRatio('#6366f1', '#ffffff'), contrastRatio('#ffffff', '#6366f1'))
})

test('a malformed colour keeps white text', () => {
  for (const bad of ['', 'red', '#fff', '#12345g']) assert.equal(readableTextOn(bad), '#ffffff')
})

test('the week grid picks the text colour instead of fixed white', () => {
  const src = readFileSync(new URL('../../components/calendar/CalendarWeekGrid.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(src, /text-white/)
  assert.doesNotMatch(src, /opacity-80/)
  assert.equal(src.match(/readableTextOn\(/g)?.length, 2)
})
