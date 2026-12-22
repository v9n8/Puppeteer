// Unit tests for lib/notificationPause.ts (tray / Settings "Pause notifications").
// Run: node --test src/lib/__tests__/notificationPause.test.mjs
import { test, mock } from 'node:test'
import assert from 'node:assert/strict'
import { activePause, createPauseTracker, PAUSE_RECHECK_MS, pauseClock, pauseTrayItems } from '../notificationPause.ts'

const t = (key, named) => (named ? `${key} ${JSON.stringify(named)}` : key)

test('activePause is null at or after the deadline and for junk', () => {
  assert.equal(activePause(2000, 1999), 2000)
  assert.equal(activePause(2000, 2000), null)
  assert.equal(activePause(2000, 2001), null)
  assert.equal(activePause(0, 1), null)
  assert.equal(activePause(Number.NaN, 0), null)
  assert.equal(activePause(Number.POSITIVE_INFINITY, 0), null)
})

test('pauseClock pads hours and minutes', () => {
  const until = new Date(2026, 11, 22, 8, 5).getTime()
  assert.equal(pauseClock(until), '08:05')
  assert.equal(pauseClock(new Date(2026, 11, 22, 23, 59).getTime()), '23:59')
})

test('pauseTrayItems switches between presets and resume', () => {
  const ids = (items) => items.filter((i) => i.kind === 'item').map((i) => i.id)

  const [sep, idle] = pauseTrayItems(null, t)
  assert.equal(sep.kind, 'separator')
  assert.equal(idle.kind, 'submenu')
  assert.equal(idle.label, 'tray.pause.title')
  // Same ids as tray.rs `pause_ids_route_to_presets`.
  assert.deepEqual(ids(idle.items), ['tray:pause:1h', 'tray:pause:3h', 'tray:pause:morning'])
  assert.ok(!idle.items.some((i) => i.kind === 'header'))

  const until = new Date(2026, 11, 22, 9, 30).getTime()
  const [, paused] = pauseTrayItems(until, t)
  assert.equal(paused.label, 'tray.pause.title')
  assert.deepEqual(ids(paused.items), ['tray:pause:off'])
  assert.deepEqual(paused.items[0], { kind: 'header', label: 'tray.pause.pausedUntil {"time":"09:30"}' })
})

const HOUR = 3_600_000
const T0 = new Date(2026, 11, 22, 23, 0).getTime()

// Two clocks, as in a real webview: timers run on monotonic time (`mock.timers`),
// the wall clock (`Date.now`) can jump on its own (sleep, clock set by the user).
function withFakeClock(body) {
  return () => {
    let wall = T0
    mock.timers.enable({ apis: ['setInterval'] })
    const now = mock.method(Date, 'now', () => wall)
    const clock = {
      jump(ms) { wall += ms },
      run(ms) {
        for (let left = ms; left > 0; left -= PAUSE_RECHECK_MS) {
          wall += PAUSE_RECHECK_MS
          mock.timers.tick(PAUSE_RECHECK_MS)
        }
      },
    }
    try {
      body(clock)
    } finally {
      now.mock.restore()
      mock.timers.reset()
    }
  }
}

// The tracker against a fake backend that, like pause.rs, compares the wall clock.
function trackerWithBackend(deadline) {
  const seen = []
  let reloads = 0
  const tracker = createPauseTracker(
    (until) => seen.push(until),
    () => {
      reloads++
      tracker.set(deadline > Date.now() ? deadline : 0)
    },
  )
  tracker.set(deadline)
  return { tracker, seen, last: () => seen.at(-1), reloads: () => reloads }
}

test('after the machine sleeps past the deadline the pause ends on the next check', withFakeClock((clock) => {
  const b = trackerWithBackend(T0 + HOUR)
  assert.equal(b.last(), T0 + HOUR)
  // Asleep: the wall clock jumps 10 h, no timer ran meanwhile.
  clock.jump(10 * HOUR)
  assert.equal(b.last(), T0 + HOUR)
  clock.run(PAUSE_RECHECK_MS)
  assert.equal(b.last(), 0)
  // The interval stopped with the pause: no more backend calls.
  const reloads = b.reloads()
  clock.run(10 * PAUSE_RECHECK_MS)
  assert.equal(b.reloads(), reloads)
}))

test('waking up, a focus check ends an expired pause at once', withFakeClock((clock) => {
  const b = trackerWithBackend(T0 + HOUR)
  clock.jump(2 * HOUR)
  b.tracker.check()
  assert.equal(b.last(), 0)
}))

test('a clock set back keeps the pause until the wall clock reaches the deadline', withFakeClock((clock) => {
  const b = trackerWithBackend(T0 + HOUR)
  clock.jump(-HOUR)
  // One real hour later the wall clock reads T0: the backend still drops banners.
  clock.run(HOUR)
  assert.equal(b.last(), T0 + HOUR)
  // Never shown as "not paused" meanwhile: the menu would offer no Resume.
  assert.ok(!b.seen.includes(0))
  clock.run(HOUR)
  assert.equal(b.last(), 0)
}))
