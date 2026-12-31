// Unit tests for lib/scheduleLastRun.ts: the chip a schedule's last run shows.
// Run: node --test src/lib/__tests__/scheduleLastRun.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { lastRunChip } from '../scheduleLastRun.ts'

const json = (rel) => JSON.parse(readFileSync(new URL(rel, import.meta.url), 'utf8'))
const locales = {
  en: json('../../i18n/locales/en/schedules.json').lastRun,
  vi: json('../../i18n/locales/vi/schedules.json').lastRun,
}

const START = '2026-12-31T02:00:00Z'
const run = (over = {}) => ({
  run_id: 'r1',
  status: 'done',
  end_reason: null,
  started_at: START,
  ended_at: '2026-12-31T02:12:00Z',
  waiting_permission: false,
  ...over,
})
const NOW = Date.parse('2026-12-31T02:05:09Z')

test('no last run, or a status a schedule run does not end in, gives no chip', () => {
  assert.equal(lastRunChip(null), null)
  for (const status of ['fetched', 'draft', 'constructor']) assert.equal(lastRunChip(run({ status })), null, status)
})

test('a done run shows its duration, or plain "done" when a stamp is missing', () => {
  assert.deepEqual(lastRunChip(run()), { tone: 'success', key: 'doneFor', params: { duration: '12m 00s' } })
  assert.deepEqual(lastRunChip(run({ ended_at: null })), { tone: 'success', key: 'done', params: {} })
  assert.deepEqual(lastRunChip(run({ started_at: null })), { tone: 'success', key: 'done', params: {} })
  assert.deepEqual(lastRunChip(run({ ended_at: 'garbage' })), { tone: 'success', key: 'done', params: {} })
})

test('a running run counts from its start to now', () => {
  const live = run({ status: 'running', ended_at: null })
  assert.deepEqual(lastRunChip(live, { now: NOW }), { tone: 'running', key: 'runningFor', params: { duration: '5m 09s' } })
  assert.deepEqual(lastRunChip({ ...live, started_at: null }, { now: NOW }), { tone: 'running', key: 'running', params: {} })
})

test('a running run waiting for a permission answer says so; the live count wins over the backend snapshot', () => {
  const live = run({ status: 'running', ended_at: null })
  const flagged = { ...live, waiting_permission: true }
  const waiting = { tone: 'warning', key: 'waitingPermission', params: {} }
  // No live value: this window does not hold the run, the backend flag decides.
  assert.deepEqual(lastRunChip(flagged, { now: NOW }), waiting)
  assert.equal(lastRunChip(live, { now: NOW }).key, 'runningFor')
  // A live value is fresher than the list: it can raise and clear the flag.
  assert.deepEqual(lastRunChip(live, { now: NOW, pendingPermissions: 2 }), waiting)
  assert.equal(lastRunChip(flagged, { now: NOW, pendingPermissions: 0 }).key, 'runningFor')
  assert.equal(lastRunChip(live, { now: NOW, pendingPermissions: 0 }).key, 'runningFor')
  // A run that ended no longer waits, whatever a stale store says.
  assert.equal(lastRunChip(run(), { pendingPermissions: 1 }).key, 'doneFor')
})

test('a stopped run names the reason when it is known', () => {
  const stopped = (end_reason) => lastRunChip(run({ status: 'cancelled', end_reason }))
  assert.deepEqual(stopped('quota'), { tone: 'warning', key: 'stoppedQuota', params: {} })
  assert.deepEqual(stopped('app_closed'), { tone: 'warning', key: 'stoppedAppClosed', params: {} })
  assert.deepEqual(stopped(null), { tone: 'warning', key: 'stopped', params: {} })
  assert.deepEqual(stopped('something_new'), { tone: 'warning', key: 'stopped', params: {} })
})

test('a failed run reads "failed" unless an unattended limit stopped it', () => {
  for (const end_reason of [null, 'no_result', 'quota']) {
    assert.deepEqual(lastRunChip(run({ status: 'failed', end_reason })), { tone: 'error', key: 'failed', params: {} })
  }
})

test('an unattended limit stop names the limit', () => {
  const failed = (end_reason) => lastRunChip(run({ status: 'failed', end_reason }))
  assert.deepEqual(failed('unattended_time'), { tone: 'error', key: 'stoppedTimeLimit', params: {} })
  assert.deepEqual(failed('unattended_turns'), { tone: 'error', key: 'stoppedTurnLimit', params: {} })
  // Only a failed run maps: a Stop wins over the limit and ends with no reason.
  assert.equal(lastRunChip(run({ status: 'cancelled', end_reason: 'unattended_time' })).key, 'stopped')
})

test('every chip key has an en and a vi text, with the words of the spec in vi', () => {
  const keys = [
    'done', 'doneFor', 'running', 'runningFor', 'waitingPermission',
    'stopped', 'stoppedQuota', 'stoppedAppClosed', 'stoppedTimeLimit', 'stoppedTurnLimit', 'failed',
  ]
  for (const lang of ['en', 'vi']) {
    assert.deepEqual(Object.keys(locales[lang]).sort(), [...keys].sort(), lang)
    for (const k of ['doneFor', 'runningFor']) assert.match(locales[lang][k], /\{duration\}/, `${lang}.${k}`)
  }
  assert.equal(locales.vi.done, 'Xong')
  assert.equal(locales.vi.running, 'Đang chạy')
  assert.equal(locales.vi.waitingPermission, 'Chờ bạn duyệt quyền')
  assert.equal(locales.vi.failed, 'Lỗi')
  assert.equal(locales.vi.stoppedTimeLimit, 'Dừng: hết giờ cho phép')
  assert.equal(locales.vi.stoppedTurnLimit, 'Dừng: hết số lần gọi model')
  for (const k of ['stoppedQuota', 'stoppedAppClosed', 'stoppedTimeLimit', 'stoppedTurnLimit']) assert.match(locales.vi[k], /^Dừng: /, k)
})
