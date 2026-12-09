// Unit tests for the week start setting (lib/weekStart.ts) and the Calendar screen's
// week / month bounds (lib/calendar.ts).
// Run: node --test src/lib/__tests__/weekStart.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { DEFAULT_WEEK_START, WEEK_START_SETTING, parseWeekStart } from '../weekStart.ts'
import { fmtLocal, monthGridBounds, startOfWeek } from '../calendar.ts'

test('the setting key matches the backend field', () => {
  assert.equal(WEEK_START_SETTING, 'week_start')
})

test('only "sunday" starts the week on Sunday; unset or unknown is Monday', () => {
  assert.equal(parseWeekStart('sunday'), 0)
  assert.equal(parseWeekStart('monday'), 1)
  for (const raw of [undefined, null, '', 'Sunday', ' sunday', 'tuesday', 0, 1]) {
    assert.equal(parseWeekStart(raw), DEFAULT_WEEK_START, String(raw))
  }
})

test('Settings shows an unknown stored value as Monday before taking the save snapshot', () => {
  // Static check: the repo has no component-mount tests.
  const form = readFileSync(new URL('../../components/settings/useSettingsForm.ts', import.meta.url), 'utf8')
  const load = form.match(/async function load\(\) \{([\s\S]*?)\n  \}/)
  assert.ok(load, 'load() not found')
  // The value mapping itself is tested in settingsFollow.test.mjs (normalizeFormSetting).
  assert.match(load[1], /for \(const key of \[[^\]]*'week_start'[^\]]*\] as const\)/, 'week_start is not in the normalized keys')
  const normalize = load[1].indexOf('settings.value[key] = normalizeFormSetting(key, settings.value[key])')
  assert.ok(normalize >= 0, 'week_start is not normalized on load')
  // Before lastSaved, so the normalized value is not auto-saved back.
  assert.ok(normalize < load[1].indexOf('lastSaved = { ...settings.value }'))
})

test('startOfWeek with a Monday start (the default)', () => {
  // 2026-12-02 is a Wednesday; 2026-12-06 a Sunday.
  assert.equal(fmtLocal(startOfWeek(new Date(2026, 11, 2, 15, 30))), '2026-11-30')
  assert.equal(fmtLocal(startOfWeek(new Date(2026, 11, 6), 1)), '2026-11-30')
  assert.equal(fmtLocal(startOfWeek(new Date(2026, 11, 7), 1)), '2026-12-07')
})

test('startOfWeek with a Sunday start', () => {
  assert.equal(fmtLocal(startOfWeek(new Date(2026, 11, 2, 15, 30), 0)), '2026-11-29')
  assert.equal(fmtLocal(startOfWeek(new Date(2026, 11, 6), 0)), '2026-12-06')
  assert.equal(fmtLocal(startOfWeek(new Date(2026, 11, 5), 0)), '2026-11-29')
  assert.equal(startOfWeek(new Date(2026, 11, 2, 15, 30), 0).getHours(), 0)
})

test('monthGridBounds covers the 42 days the month grid shows', () => {
  const days = (b) => Math.round((b.end - b.start) / 86_400_000)
  // December 2026 starts on a Tuesday.
  const mon = monthGridBounds(new Date(2026, 11, 15), 1)
  assert.equal(fmtLocal(mon.start), '2026-11-30')
  assert.equal(fmtLocal(mon.end), '2027-01-11')
  assert.equal(days(mon), 42)
  const sun = monthGridBounds(new Date(2026, 11, 15), 0)
  assert.equal(fmtLocal(sun.start), '2026-11-29')
  assert.equal(fmtLocal(sun.end), '2027-01-10')
  assert.equal(days(sun), 42)
  // February 2026 fills exactly four weeks from a Sunday: the grid still shows 6 rows.
  const feb = monthGridBounds(new Date(2026, 1, 10), 0)
  assert.equal(fmtLocal(feb.start), '2026-02-01')
  assert.equal(fmtLocal(feb.end), '2026-03-15')
})
