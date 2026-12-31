// Calendar shortcuts (←/→/N…) must do nothing while the event detail drawer is
// open, or the week moves / a create form opens behind it. Static check: the repo
// has no component-mount tests.
// Run: node --test src/lib/__tests__/calendarKeysDetailOpen.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const VIEW = new URL('../../views/CalendarView.vue', import.meta.url)

test('Calendar key handler returns first while the detail drawer is open', () => {
  const src = readFileSync(VIEW, 'utf8')
  const body = src.match(/useCalendarKeys\(action => \{([\s\S]*?)\n\}\)/)
  assert.ok(body, 'useCalendarKeys callback not found')
  const firstStatement = body[1].split('\n').map((l) => l.trim()).find((l) => l && !l.startsWith('//'))
  // An unused Esc returns false, so its default is kept (useCalendarKeys).
  assert.match(firstStatement, /^if \(.*\bdetailOpen\.value\b.*\) return( action === 'back' \? false : undefined)?$/)
})
