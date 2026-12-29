// Unit tests for lib/visibleInterval.ts: polls that sleep while the window is hidden
// and catch up once when it shows again. Run: node --test src/lib/__tests__/visibleInterval.test.mjs
import { test, mock } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { visibleInterval } from '../visibleInterval.ts'

// A visibility source the test flips by hand, standing in for `document`.
function fakeVisibility(hidden) {
  const listeners = new Set()
  return {
    hidden,
    isHidden() { return this.hidden },
    onChange(cb) {
      listeners.add(cb)
      return () => listeners.delete(cb)
    },
    setHidden(value) {
      this.hidden = value
      for (const cb of [...listeners]) cb()
    },
    listenerCount() { return listeners.size },
  }
}

function withFakeTimers(body) {
  return () => {
    mock.timers.enable({ apis: ['setInterval'] })
    try {
      body()
    } finally {
      mock.timers.reset()
    }
  }
}

test('ticks while visible and never calls up front', withFakeTimers(() => {
  const source = fakeVisibility(false)
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000, { source })
  assert.equal(calls, 0)
  mock.timers.tick(3000)
  assert.equal(calls, 3)
  stop()
}))

test('hiding pauses; showing calls once at once and resumes', withFakeTimers(() => {
  const source = fakeVisibility(false)
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000, { source })
  mock.timers.tick(1000)
  assert.equal(calls, 1)
  source.setHidden(true)
  mock.timers.tick(60_000)
  assert.equal(calls, 1, 'no ticks while hidden')
  source.setHidden(false)
  assert.equal(calls, 2, 'stale data is refreshed as soon as the window shows')
  mock.timers.tick(1000)
  assert.equal(calls, 3, 'the interval runs again')
  stop()
}))

test('starting hidden arms nothing until the window shows', withFakeTimers(() => {
  const source = fakeVisibility(true)
  let calls = 0
  const stop = visibleInterval(() => calls++, 500, { source })
  mock.timers.tick(5000)
  assert.equal(calls, 0)
  source.setHidden(false)
  assert.equal(calls, 1)
  mock.timers.tick(500)
  assert.equal(calls, 2)
  stop()
}))

test('refreshOnVisible: false waits for the next tick instead', withFakeTimers(() => {
  const source = fakeVisibility(true)
  let calls = 0
  const stop = visibleInterval(() => calls++, 500, { source, refreshOnVisible: false })
  source.setHidden(false)
  assert.equal(calls, 0)
  mock.timers.tick(500)
  assert.equal(calls, 1)
  stop()
}))

test('a repeated visible event neither refreshes nor doubles the interval', withFakeTimers(() => {
  const source = fakeVisibility(false)
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000, { source })
  source.setHidden(false)
  source.setHidden(false)
  assert.equal(calls, 0)
  mock.timers.tick(1000)
  assert.equal(calls, 1)
  stop()
}))

test('after stop, visibility events do nothing and the listener is gone', withFakeTimers(() => {
  const source = fakeVisibility(false)
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000, { source })
  stop()
  stop()
  assert.equal(source.listenerCount(), 0)
  mock.timers.tick(5000)
  source.setHidden(true)
  source.setHidden(false)
  assert.equal(calls, 0)
}))

test('stopping while hidden keeps it stopped when the window shows', withFakeTimers(() => {
  const source = fakeVisibility(false)
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000, { source })
  source.setHidden(true)
  stop()
  source.setHidden(false)
  mock.timers.tick(5000)
  assert.equal(calls, 0)
}))

test('a catch-up call that throws still leaves the interval running', withFakeTimers(() => {
  const source = fakeVisibility(true)
  let calls = 0
  const stop = visibleInterval(() => {
    calls++
    if (calls === 1) throw new Error('refresh failed')
  }, 1000, { source })
  assert.throws(() => source.setHidden(false), /refresh failed/)
  mock.timers.tick(1000)
  assert.equal(calls, 2, 'the poll survives a failed catch-up')
  stop()
}))

test('without a visibility source it always runs', withFakeTimers(() => {
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000, { source: null })
  mock.timers.tick(2000)
  assert.equal(calls, 2)
  stop()
}))

test('outside a browser (no document) the default source is none, so it always runs', withFakeTimers(() => {
  assert.equal(typeof document, 'undefined')
  let calls = 0
  const stop = visibleInterval(() => calls++, 1000)
  mock.timers.tick(2000)
  assert.equal(calls, 2)
  stop()
}))

// The polls and clocks that only matter while someone looks at the window. Polls
// that must keep running while it is hidden (run reconcile in App.vue, secret
// auto-hide, pairing countdown, ping / IPC hello retries) stay on setInterval.
const PAUSED_WHILE_HIDDEN = [
  'stores/remoteControl.ts',
  'stores/openWindows.ts',
  'stores/backgroundProcesses.ts',
  'components/UsageRings.vue',
  'components/UpdateDialog.vue',
  'components/running/RunningSessionsTab.vue',
  'components/sessions/CacheExpiryChip.vue',
  'components/sessions/useRunningClock.ts',
  'components/sessions/useRunSubagents.ts',
  'components/sessions/useSubagentTranscript.ts',
  'components/remote/RemoteControlSettings.vue',
  'components/remote/RemotePushSettings.vue',
  'components/remote/RemoteSessionModal.vue',
  'views/StatsView.vue',
  'views/PrInboxView.vue',
]

test('background polls and clocks use visibleInterval, not setInterval', () => {
  for (const file of PAUSED_WHILE_HIDDEN) {
    const src = readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8')
    assert.match(src, /visibleInterval\(/, file)
    assert.doesNotMatch(src, /setInterval\(/, file)
  }
})

// The agents panel and the turn status bar tick on the same composable as the
// cards, so the three 1 s clocks can't drift apart. It cleans up on scope
// dispose, which a composable called outside a component setup also gets.
test('the 1 s clocks share useRunningClock', () => {
  const read = (file) => readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8')
  for (const file of ['components/sessions/useRunSubagents.ts', 'components/sessions/useTurnStatus.ts']) {
    assert.match(read(file), /useRunningClock\(/, file)
  }
  const clock = read('components/sessions/useRunningClock.ts')
  assert.match(clock, /onScopeDispose\(/)
  assert.doesNotMatch(clock, /onBeforeUnmount/)
})
