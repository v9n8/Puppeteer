// Unit tests for lib/serverTestLock.ts (one connection test per server at a time).
// Run: node --test src/lib/__tests__/serverTestLock.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createServerTestLock } from '../serverTestLock.ts'

/** A test the caller finishes by hand, counting how many really started. */
function harness() {
  const seq = new Map()
  const lock = createServerTestLock((id) => seq.get(id))
  const started = []
  const start = (label) => () => new Promise((resolve, reject) => started.push({ label, resolve, reject }))
  return { seq, lock, started, start }
}

const tick = () => new Promise((resolve) => setImmediate(resolve))

test('a test asked for while one runs on the same settings shares it', async () => {
  const { lock, started, start } = harness()
  const a = lock.run('s1', start('a'), true)
  const b = lock.run('s1', start('b'), true)
  assert.equal(started.length, 1)
  started[0].resolve('ok-a')
  assert.deepEqual(await Promise.all([a, b]), ['ok-a', 'ok-a'])
})

test('other servers never wait on each other', () => {
  const { lock, started, start } = harness()
  void lock.run('s1', start('a'), true)
  void lock.run('s2', start('b'), true)
  assert.deepEqual(started.map((s) => s.label), ['a', 'b'])
})

test('a test started before a save is not reused: the caller waits, then tests the new target', async () => {
  const { seq, lock, started, start } = harness()
  seq.set('s1', 1)
  const old = lock.run('s1', start('old'), true)
  seq.set('s1', 2) // the user saved a new host meanwhile
  const fresh = lock.run('s1', start('fresh'), true)
  const alsoFresh = lock.run('s1', start('other'), true)
  await tick()
  assert.equal(started.length, 1, 'never two tests of one server at once')
  started[0].resolve('old-result')
  assert.equal(await old, 'old-result')
  await tick()
  assert.deepEqual(started.map((s) => s.label), ['old', 'fresh'], 'both waiters share one fresh test')
  started[1].resolve('fresh-result')
  assert.deepEqual(await Promise.all([fresh, alsoFresh]), ['fresh-result', 'fresh-result'])
})

test('a run that must not share (a confirmed trust) waits for the running test, then runs', async () => {
  const { lock, started, start } = harness()
  const testRun = lock.run('s1', start('test'), true)
  const trust = lock.run('s1', start('trust'), false)
  await tick()
  assert.equal(started.length, 1)
  started[0].resolve('test-result')
  await testRun
  await tick()
  assert.deepEqual(started.map((s) => s.label), ['test', 'trust'])
  // A Test meanwhile shares the trust, which ends in a test of the same settings.
  const during = lock.run('s1', start('during'), true)
  started[1].resolve('trusted')
  assert.deepEqual(await Promise.all([trust, during]), ['trusted', 'trusted'])
  assert.equal(started.length, 2)
})

test('a waiter still runs when the run it waited on rejects', async () => {
  const { lock, started, start } = harness()
  const first = lock.run('s1', start('a'), true)
  const second = lock.run('s1', start('b'), false)
  started[0].reject(new Error('boom'))
  await assert.rejects(first, /boom/)
  await tick()
  started[1].resolve('b-ok')
  assert.equal(await second, 'b-ok')
})

test('once a run settles the next call starts a new one', async () => {
  const { lock, started, start } = harness()
  const a = lock.run('s1', start('a'), true)
  started[0].resolve(1)
  await a
  void lock.run('s1', start('b'), true)
  assert.equal(started.length, 2)
})

// The screen wires its tests and trusts through the lock and ticks a display clock.
test('ServersView: tests and trusts go through the lock; ages read a clock that only ticks while shown', () => {
  const view = readFileSync(new URL('../../views/ServersView.vue', import.meta.url), 'utf8')
  assert.match(view, /testLock\.run\(id, \(\) => probe\(id, reload\), true\)/)
  assert.match(view, /testLock\.run\(id, \(\) => trustAndProbe\(id, expected\), false\)/)
  assert.doesNotMatch(view, /inFlight/)
  assert.match(view, /visibleInterval\(\(\) => \(now\.value = Date\.now\(\)\), CLOCK_TICK_MS\)/)
  assert.match(view, /onDeactivated\(\(\) => \{\s*shown = false\s*stopClock\(\)/)
  // The Project page's server rows tick the same way, stopped when the tab goes away.
  const project = readFileSync(new URL('../../components/projects/ProjectServers.vue', import.meta.url), 'utf8')
  assert.match(project, /const stopTick = visibleInterval\(\(\) => \(now\.value = Date\.now\(\)\), 60_000\)\s*onUnmounted\(stopTick\)/)
  // The age labels and stale dots read the clock, never a render-time Date.now().
  for (const file of ['views/ServersView.vue', 'components/servers/ServerDetail.vue', 'components/servers/ServerOverview.vue', 'components/projects/ProjectServers.vue']) {
    const src = readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8')
    assert.doesNotMatch(src, /(serverCheckAge|serverStaleAge)\([^)]*Date\.now\(\)/, file)
  }
})
