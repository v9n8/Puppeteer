// Unit tests for lib/serverRows.ts (Servers screen filtering, tag editing,
// check freshness and the test queue).
// Run: node --test src/lib/__tests__/serverRows.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { GROUP_NONE } from '../listGroups.ts'
import {
  addTags,
  allServerTags,
  AUTO_TEST_AFTER_MS,
  filterServers,
  groupServers,
  joinTags,
  LEGEND_DOTS,
  needsAutoTest,
  runLimited,
  sameTarget,
  serverCheckAge,
  serverDot,
  serverFreshness,
  serverStaleAge,
  serverStatus,
  sshCommand,
  STALE_AFTER_MS,
  summarizeTests,
  TEST_CONCURRENCY,
  withTestResult,
} from '../serverRows.ts'

const server = (id, over = {}) => ({
  id,
  label: id,
  host: `${id}.example.com`,
  port: 22,
  username: 'root',
  tags: null,
  status: null,
  ...over,
})

const servers = [
  server('prod-admin', { host: '203.0.113.20', tags: 'prod, vn', status: 'online' }),
  server('sora', { username: 'ops', tags: 'stg', status: 'offline' }),
  server('scratch'),
]

const all = { search: '', tag: '' }

test('serverStatus maps null to unknown', () => {
  assert.equal(serverStatus({ status: null }), 'unknown')
  assert.equal(serverStatus({ status: 'unknown' }), 'unknown')
  assert.equal(serverStatus({ status: 'online' }), 'online')
})

test('filterServers searches label, host, username and tags', () => {
  const ids = (f) => filterServers(servers, { ...all, ...f }).map((s) => s.id)
  assert.deepEqual(ids({}), ['prod-admin', 'sora', 'scratch'])
  assert.deepEqual(ids({ search: '203.0.113' }), ['prod-admin'])
  assert.deepEqual(ids({ search: 'OPS' }), ['sora'])
  assert.deepEqual(ids({ search: 'vn root' }), ['prod-admin'])
})

test('filterServers applies the tag filter', () => {
  const ids = (f) => filterServers(servers, { ...all, ...f }).map((s) => s.id)
  assert.deepEqual(ids({ tag: 'vn' }), ['prod-admin'])
  assert.deepEqual(ids({ tag: 'stg', search: 'root' }), [])
})

test('allServerTags is de-duplicated and sorted', () => {
  assert.deepEqual(allServerTags([...servers, server('x', { tags: 'vn,dev' })]), ['dev', 'prod', 'stg', 'vn'])
})

test('groupServers groups by first tag, untagged last', () => {
  const groups = groupServers(servers, 'Untagged')
  assert.deepEqual(
    groups.map((g) => [g.key, g.label, g.rows.map((r) => r.id)]),
    [
      ['prod', 'prod', ['prod-admin']],
      ['stg', 'stg', ['sora']],
      [GROUP_NONE, 'Untagged', ['scratch']],
    ],
  )
})

test('addTags splits on commas and skips duplicates', () => {
  assert.deepEqual(addTags(['prod'], ' vn, prod ,, sg'), ['prod', 'vn', 'sg'])
  assert.deepEqual(addTags([], '  '), [])
})

test('joinTags stores a comma-separated string or null', () => {
  assert.equal(joinTags(['prod', ' vn ', 'prod']), 'prod, vn')
  assert.equal(joinTags([]), null)
})

test('sshCommand always includes the port', () => {
  assert.equal(sshCommand({ host: '1.2.3.4', port: 2222, username: 'ops' }), 'ssh -p 2222 ops@1.2.3.4')
})

test('summarizeTests counts rejections as offline', () => {
  assert.deepEqual(
    summarizeTests([
      { status: 'fulfilled', value: { ok: true } },
      { status: 'fulfilled', value: { ok: false } },
      { status: 'rejected', reason: new Error('x') },
    ]),
    { online: 1, offline: 2 },
  )
})

test('serverDot: a running test wins, otherwise the stored status', () => {
  assert.deepEqual(serverDot('online', true), { tone: 'testing', labelKey: 'servers.list.status.testing' })
  assert.deepEqual(serverDot('online', false), { tone: 'online', labelKey: 'servers.list.status.online' })
  assert.deepEqual(serverDot('offline', false), { tone: 'offline', labelKey: 'servers.list.status.offline' })
  assert.deepEqual(serverDot('unknown', false), { tone: 'unknown', labelKey: 'servers.list.status.notChecked' })
})

// ── Freshness ───────────────────────────────────────────────────────────────

const NOW = Date.parse('2026-12-31T12:00:00Z')
const checkedAgo = (ms) => ({ last_checked_at: new Date(NOW - ms).toISOString() })
const MIN = 60_000
const HOUR = 60 * MIN

test('C-3 constants', () => {
  assert.equal(AUTO_TEST_AFTER_MS, 15 * 60_000)
  assert.equal(STALE_AFTER_MS, 24 * 3_600_000)
  assert.equal(TEST_CONCURRENCY, 4)
})

test('serverFreshness: never, then fresh up to exactly 24 h, stale after', () => {
  for (const v of [null, '', 'abc', '2026-13-45T00:00:00Z']) {
    assert.equal(serverFreshness({ last_checked_at: v }, NOW), 'never', JSON.stringify(v))
  }
  assert.equal(serverFreshness(checkedAgo(MIN), NOW), 'fresh')
  assert.equal(serverFreshness(checkedAgo(STALE_AFTER_MS), NOW), 'fresh')
  assert.equal(serverFreshness(checkedAgo(STALE_AFTER_MS + 1), NOW), 'stale')
})

test('serverFreshness reads both stored formats (Rust +00:00 and the sidecar)', () => {
  assert.equal(serverFreshness({ last_checked_at: '2026-12-31T11:59:00.123456+00:00' }, NOW), 'fresh')
  assert.equal(serverFreshness({ last_checked_at: '2026-12-29T11:59:00+00:00' }, NOW), 'stale')
})

test('serverFreshness: a check stamped in the future (skewed clock) is fresh', () => {
  assert.equal(serverFreshness(checkedAgo(-HOUR), NOW), 'fresh')
})

test('needsAutoTest: never, or older than exactly 15 min', () => {
  assert.equal(needsAutoTest({ last_checked_at: null }, NOW), true)
  assert.equal(needsAutoTest({ last_checked_at: '' }, NOW), true)
  assert.equal(needsAutoTest({ last_checked_at: 'abc' }, NOW), true)
  assert.equal(needsAutoTest(checkedAgo(14 * MIN), NOW), false)
  assert.equal(needsAutoTest(checkedAgo(AUTO_TEST_AFTER_MS), NOW), false)
  assert.equal(needsAutoTest(checkedAgo(AUTO_TEST_AFTER_MS + 1), NOW), true)
})

test('needsAutoTest: a check more than 60 s in the future is tested again', () => {
  assert.equal(needsAutoTest(checkedAgo(-MIN), NOW), false)
  assert.equal(needsAutoTest(checkedAgo(-MIN - 1), NOW), true)
})

// A stub `t` that shows the key and its params.
const tr = (key, params) => (params ? `${key}${JSON.stringify(params)}` : key)

test('serverCheckAge: "ago" labels, a date past a month, null when unreadable', () => {
  assert.equal(serverCheckAge({ last_checked_at: null }, NOW, tr), null)
  assert.equal(serverCheckAge({ last_checked_at: 'abc' }, NOW, tr), null)
  assert.equal(serverCheckAge(checkedAgo(30_000), NOW, tr), 'servers.freshness.justNow')
  assert.equal(serverCheckAge(checkedAgo(-HOUR), NOW, tr), 'servers.freshness.justNow')
  assert.equal(serverCheckAge(checkedAgo(5 * MIN), NOW, tr), 'servers.freshness.minsAgo{"n":5}')
  assert.equal(serverCheckAge(checkedAgo(3 * HOUR + 59 * MIN), NOW, tr), 'servers.freshness.hoursAgo{"n":3}')
  assert.equal(serverCheckAge(checkedAgo(2 * 24 * HOUR), NOW, tr), 'servers.freshness.daysAgo{"n":2}')
  assert.match(serverCheckAge(checkedAgo(40 * 24 * HOUR), NOW, tr), /^\d{2}\/\d{2}\/\d{4}$/)
})

test('serverStaleAge: the age text only past 24 h, null when fresh or never checked', () => {
  assert.equal(serverStaleAge({ last_checked_at: null }, NOW, tr), null)
  assert.equal(serverStaleAge({ last_checked_at: 'abc' }, NOW, tr), null)
  assert.equal(serverStaleAge(checkedAgo(STALE_AFTER_MS), NOW, tr), null)
  assert.equal(serverStaleAge(checkedAgo(2 * 24 * HOUR), NOW, tr), 'servers.freshness.daysAgo{"n":2}')
  assert.equal(serverDot('online', false, serverStaleAge(checkedAgo(3 * 24 * HOUR), NOW, tr)).tone, 'stale')
  assert.equal(serverDot('online', false, serverStaleAge(checkedAgo(HOUR), NOW, tr)).tone, 'online')
})

test('serverDot: a stale age wins over the stored status, a running test wins over both', () => {
  const stale = { tone: 'stale', labelKey: 'servers.freshness.staleLabel', labelParams: { age: '2d' } }
  assert.deepEqual(serverDot('online', false, '2d'), stale)
  assert.deepEqual(serverDot('offline', false, '2d'), stale)
  assert.deepEqual(serverDot('online', true, '2d'), { tone: 'testing', labelKey: 'servers.list.status.testing' })
  assert.deepEqual(serverDot('offline', false, null), { tone: 'offline', labelKey: 'servers.list.status.offline' })
})

test('LEGEND_DOTS: the stored states, then Stale without an age', () => {
  assert.deepEqual(LEGEND_DOTS.map((d) => d.tone), ['online', 'offline', 'unknown', 'stale'])
  assert.deepEqual(LEGEND_DOTS[3], { tone: 'stale', labelKey: 'servers.freshness.stale' })
})

// ── Test queue ──────────────────────────────────────────────────────────────

/** A task whose promise the test settles by hand, counting how many run at once. */
function harness() {
  const pending = new Map()
  let running = 0
  let peak = 0
  const started = []
  const fn = (item) => {
    started.push(item)
    running++
    peak = Math.max(peak, running)
    return new Promise((resolve, reject) => {
      pending.set(item, {
        resolve: (v) => { running--; resolve(v) },
        reject: (e) => { running--; reject(e) },
      })
    })
  }
  return { fn, pending, started, peak: () => peak }
}
const tick = () => new Promise((r) => setImmediate(r))

test('runLimited: never more than the limit at once, refills a slot as soon as one ends', async () => {
  const h = harness()
  const items = Array.from({ length: 10 }, (_, i) => i)
  const done = runLimited(items, 4, h.fn)
  await tick()
  assert.deepEqual(h.started, [0, 1, 2, 3])
  // The slowest of the first four (0) is still running when item 4 starts.
  h.pending.get(3).resolve({ ok: true })
  await tick()
  assert.deepEqual(h.started, [0, 1, 2, 3, 4])
  // Settle the rest out of order, newest started first.
  const settled = new Set([3])
  while (settled.size < 10) {
    const newest = h.started.filter((i) => !settled.has(i)).at(-1)
    settled.add(newest)
    h.pending.get(newest).resolve({ ok: true })
    await tick()
  }
  const results = await done
  assert.equal(h.peak(), 4)
  assert.equal(results.length, 10)
  assert.ok(results.every((r) => r.status === 'fulfilled'))
})

test('runLimited: results in input order; a rejection or a sync throw stops nothing', async () => {
  const results = await runLimited([1, 2, 3, 4, 5, 6], 4, async (n) => {
    if (n === 2) throw new Error('boom')
    if (n === 4) return Promise.reject('plain')
    await new Promise((r) => setTimeout(r, (7 - n) * 2))
    return { ok: n % 2 === 1 }
  })
  assert.deepEqual(results.map((r) => r.status), ['fulfilled', 'rejected', 'fulfilled', 'rejected', 'fulfilled', 'fulfilled'])
  assert.equal(results[1].reason.message, 'boom')
  assert.equal(results[3].reason, 'plain')
  assert.deepEqual(summarizeTests(results), { online: 3, offline: 3 })

  const syncThrow = await runLimited([1, 2], 2, (n) => {
    if (n === 1) throw new Error('sync')
    return Promise.resolve(n)
  })
  assert.deepEqual(syncThrow.map((r) => r.status), ['rejected', 'fulfilled'])
})

test('runLimited: every task fails -> all rejected, the queue still resolves', async () => {
  const results = await runLimited([1, 2, 3], 4, () => Promise.reject(new Error('down')))
  assert.ok(results.every((r) => r.status === 'rejected'))
  assert.deepEqual(summarizeTests(results), { online: 0, offline: 3 })
})

test('runLimited: empty input, a limit above the count, and a bad limit counts as 1', async () => {
  assert.deepEqual(await runLimited([], 4, async () => 1), [])
  const few = harness()
  const two = runLimited(['a', 'b'], 4, few.fn)
  await tick()
  assert.deepEqual(few.started, ['a', 'b'])
  few.pending.get('a').resolve(1)
  few.pending.get('b').resolve(2)
  assert.deepEqual((await two).map((r) => r.value), [1, 2])

  for (const limit of [0, -1, NaN, Infinity, 1.5]) {
    const h = harness()
    const done = runLimited([1, 2, 3], limit, h.fn)
    for (let i = 1; i <= 3; i++) {
      await tick()
      assert.equal(h.started.length, i, `limit ${limit}: one at a time`)
      h.pending.get(i).resolve(i)
    }
    assert.deepEqual((await done).map((r) => r.value), [1, 2, 3], `limit ${limit}`)
  }
})

test('withTestResult: the row as the backend stores it after a test', () => {
  const row = { ...server('a', { status: 'offline' }), last_checked_at: null, last_error_code: 'auth', last_error_detail: 'denied' }
  const passed = withTestResult(row, { ok: true, message: 'ok', code: null, detail: null }, 'T1')
  assert.deepEqual(passed, { ...row, status: 'online', last_checked_at: 'T1', last_error_code: null, last_error_detail: null })
  const failed = withTestResult(row, { ok: false, message: 'x', code: 'timeout', detail: 'slow' }, 'T2')
  assert.deepEqual(failed, { ...row, status: 'offline', last_checked_at: 'T2', last_error_code: 'timeout', last_error_detail: 'slow' })
  assert.equal(row.status, 'offline', 'the input row is not changed')
})

test('sameTarget: any edit of host, port, user, auth or key path is another target', () => {
  const base = { host: 'h', port: 22, username: 'root', auth_method: 'key', private_key_path: null }
  assert.equal(sameTarget(base, { ...base }), true)
  for (const [k, v] of [['host', 'h2'], ['port', 2222], ['username', 'deploy'], ['auth_method', 'agent'], ['private_key_path', '/k']]) {
    assert.equal(sameTarget(base, { ...base, [k]: v }), false, k)
  }
})
