// Unit tests for lib/limitResume.ts (TR-06: the quota notice's "Continue at" and the chip).
// Run: node --test src/lib/__tests__/limitResume.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { noticeChoice, shouldNoticeQuota, timeLabel } from '../limitResume.ts'

const T = '2026-12-09T15:00:00Z'
const offer = { resume_at: null, reset_at: T }
const armed = { resume_at: T, reset_at: T }
const none = { resume_at: null, reset_at: null }

test('a known reset is offered, an armed one is announced, none leaves Close only', () => {
  assert.equal(noticeChoice(offer), 'offer')
  assert.equal(noticeChoice(armed), 'armed')
  assert.equal(noticeChoice(none), 'none')
  assert.equal(noticeChoice(null), 'none')
  assert.equal(noticeChoice(undefined), 'none')
})

test('the notice opens on a budget-over end as before, and on a blocked failed end with a reset', () => {
  assert.equal(shouldNoticeQuota('done', true, null), true)
  assert.equal(shouldNoticeQuota('cancelled', true, none), true)
  assert.equal(shouldNoticeQuota('done', false, none), false)
  // A Claude rejection ends the run failed: only with a known reset.
  assert.equal(shouldNoticeQuota('failed', false, offer), true)
  assert.equal(shouldNoticeQuota('failed', false, armed), true)
  assert.equal(shouldNoticeQuota('failed', true, none), false)
  assert.equal(shouldNoticeQuota('running', true, offer), false)
})

test('timeLabel is the local HH:MM, empty when unknown', () => {
  const at = new Date(T)
  const want = `${String(at.getHours()).padStart(2, '0')}:${String(at.getMinutes()).padStart(2, '0')}`
  assert.equal(timeLabel(T, 'en-GB', at), want)
  assert.equal(timeLabel(null), '')
  assert.equal(timeLabel('not a time'), '')
})

test('timeLabel adds the date when the reset is not today', () => {
  const at = new Date(T)
  const hhmm = timeLabel(T, 'en-GB', at)
  const days = (n) => new Date(at.getFullYear(), at.getMonth(), at.getDate() + n, 12, 0, 0)
  // A weekly reset days away must not read as today.
  const later = timeLabel(T, 'en-GB', days(-3))
  assert.notEqual(later, hhmm)
  assert.ok(later.includes(hhmm) && later.includes(String(at.getDate())), later)
  assert.equal(timeLabel(T, 'en-GB', days(0)), hhmm)
  assert.notEqual(timeLabel(T, 'vi-VN', days(-3)), timeLabel(T, 'vi-VN', at))
})

test('the notice offers the button only for a known reset and arms by run id alone', () => {
  const src = readFileSync(new URL('../../components/sessions/useQuotaNotice.ts', import.meta.url), 'utf8')
  assert.match(src, /noticeChoice\(info\)/)
  assert.match(src, /invoke\('arm_limit_resume', \{ runId \}\)/)
  assert.match(src, /confirmLabel: t\('limitResume\.continueAt'/)
})

test('a continue skipped for an unknown mode says so in the OS notice', () => {
  const src = readFileSync(new URL('../../components/PermissionNotifier.vue', import.meta.url), 'utf8')
  assert.match(src, /e\.reason === 'mode_unknown' \? 'limitResume\.reasonModeUnknown'/)
  for (const lang of ['en', 'vi']) {
    const messages = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/limitResume.json`, import.meta.url), 'utf8'))
    assert.ok(messages.reasonModeUnknown, lang)
  }
})
