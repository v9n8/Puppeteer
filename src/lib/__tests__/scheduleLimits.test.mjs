// Unit tests for lib/scheduleLimits.ts: the drawer's note on the unattended limits.
// Run: node --test src/lib/__tests__/scheduleLimits.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { limitsNote } from '../scheduleLimits.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const limits = (lang) => JSON.parse(read(`../../i18n/locales/${lang}/schedules.json`)).limits

test('the note names both limits from the settings', () => {
  assert.deepEqual(limitsNote('60', '200'), { key: 'schedules.limits.both', params: { minutes: 60, count: 200 } })
  assert.deepEqual(limitsNote('15', '1'), { key: 'schedules.limits.both', params: { minutes: 15, count: 1 } })
})

test('a limit set to 0 is left out, and no limit at all gives no note', () => {
  assert.deepEqual(limitsNote('0', '200'), { key: 'schedules.limits.calls', params: { count: 200 } })
  assert.deepEqual(limitsNote('45', '0'), { key: 'schedules.limits.minutes', params: { minutes: 45 } })
  assert.equal(limitsNote('0', '0'), null)
})

// As `runs::unattended::parse`: blank or not a whole number → the default the run gets.
test('a blank or unreadable setting shows the default the run gets', () => {
  assert.deepEqual(limitsNote('', ' '), { key: 'schedules.limits.both', params: { minutes: 60, count: 200 } })
  assert.deepEqual(limitsNote('1.5', '-3'), { key: 'schedules.limits.both', params: { minutes: 60, count: 200 } })
  assert.deepEqual(limitsNote('abc', '99999999999'), { key: 'schedules.limits.both', params: { minutes: 60, count: 200 } })
  assert.deepEqual(limitsNote(' 30 ', '+50'), { key: 'schedules.limits.both', params: { minutes: 30, count: 50 } })
})

test('the defaults match the backend ones', () => {
  const rust = read('../../../src-tauri/src/runs/unattended.rs')
  assert.match(rust, /pub const DEFAULT_MAX_TURNS: u32 = 200;/)
  assert.match(rust, /pub const DEFAULT_MAX_MINUTES: u32 = 60;/)
})

test('every note has an en and a vi text with its values, and points at Settings › Limits', () => {
  const params = { both: ['count', 'minutes'], minutes: ['minutes'], calls: ['count'] }
  for (const lang of ['en', 'vi']) {
    assert.deepEqual(Object.keys(limits(lang)).sort(), Object.keys(params).sort(), lang)
    for (const [k, want] of Object.entries(params)) {
      const names = [...new Set([...limits(lang)[k].matchAll(/\{(\w+)\}/g)].map((m) => m[1]))].sort()
      assert.deepEqual(names, want, `${lang}.${k}`)
    }
  }
  for (const text of Object.values(limits('en'))) assert.match(text, /\(Settings › Limits\)/)
  for (const text of Object.values(limits('vi'))) assert.match(text, /\(Cài đặt › Giới hạn\)/)
  assert.equal(limits('vi').both, 'Mỗi lượt chạy tối đa {minutes} phút và {count} lần gọi model (Cài đặt › Giới hạn).')
})

// The note reads the live settings: no limit value is written into the section.
test('the permission section shows the note from the app settings', () => {
  const vue = read('../../components/schedules/SchedulePermissionSection.vue')
  assert.match(vue, /limitsNote\(/)
  assert.match(vue, /useAppSettingsStore\(\)/)
  assert.doesNotMatch(vue, /\b(60|200)\b/)
})
