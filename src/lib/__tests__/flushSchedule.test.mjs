// AF-05: buffered run events are applied within ~100 ms even when the frame
// asked for them never comes (the window hid right after it was queued, and
// the WebView pauses rAF there). Run: node --test src/lib/__tests__/flushSchedule.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const { queueFlush, FLUSH_BACKUP_MS } = await import('../flushSchedule.ts')

const wait = (ms) => new Promise((r) => setTimeout(r, ms))
const timers = (raf, hidden = false) => ({ raf, timeout: (cb, ms) => setTimeout(cb, ms), hidden: () => hidden })

test('a frame that never runs is backed up by a timer within 150 ms', async () => {
  let calls = 0
  queueFlush(() => calls++, timers(() => {}))
  assert.ok(FLUSH_BACKUP_MS <= 100)
  await wait(150)
  assert.equal(calls, 1)
})

test('a frame that runs flushes once; the backup timer does nothing', async () => {
  let calls = 0
  queueFlush(() => calls++, timers((cb) => cb()))
  assert.equal(calls, 1)
  await wait(150)
  assert.equal(calls, 1)
})

test('a hidden window uses a timer only', async () => {
  let calls = 0
  let rafs = 0
  queueFlush(() => calls++, timers(() => rafs++, true))
  await wait(100)
  assert.equal(rafs, 0)
  assert.equal(calls, 1)
})

test('liveRuns schedules its flush through queueFlush', () => {
  const src = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8')
  const schedule = src.slice(src.indexOf('const scheduleFlush'), src.indexOf('fns.push(', src.indexOf('const scheduleFlush')))
  assert.match(schedule, /queueFlush\(flushEvents\)/)
  assert.doesNotMatch(src, /requestAnimationFrame\(/)
})
