// Pushing the Focus plan to Google Calendar must tell the reminders and the
// Calendar screen to re-read events now, not at their next poll. Static check:
// the repo has no store tests.
// Run: node --test src/lib/__tests__/focusPlanCalendarRefresh.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const FOCUS_AI = new URL('../../stores/focusAi.ts', import.meta.url)
const CALENDAR = new URL('../../stores/googleCalendar.ts', import.meta.url)

test('planToCalendar emits the calendar change after the push', () => {
  const src = readFileSync(FOCUS_AI, 'utf8')
  assert.match(src, /import \{[^}]*\bCALENDAR_EVENTS_CHANGED\b[^}]*\} from '@\/stores\/googleCalendar'/)
  const fn = src.match(/async function planToCalendar\([^)]*\) \{([\s\S]*?)\n  \}\n/)
  assert.ok(fn, 'planToCalendar not found')
  // In `finally`, after the invoke: a partial push also created events.
  assert.match(fn[1], /invoke<DayPlan>\('focus_plan_to_calendar'[\s\S]*\} finally \{[\s\S]*emit\(CALENDAR_EVENTS_CHANGED\)/)
})

test('the Calendar store drops its cache on a calendar change', () => {
  const src = readFileSync(CALENDAR, 'utf8')
  assert.match(src, /listen\(CALENDAR_EVENTS_CHANGED, \(\) => cache\.clear\(\)\)/)
})
