// RT-07: a live session that does not hold its log from the start (seeded
// from a history window, or opened mid-run in another window) pages in the
// older part from disk like the history pane.
// Run: node --test src/lib/__tests__/livePaging.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { mergeTailWithLive, pagingFromHistory, prependPage, COMPLETE_PAGING, toolIndexOf, readLiveBackTo } =
  await import('../livePaging.ts')

const user = (text, extra = {}) => ({ kind: 'user', text, ...extra })
const tool = (id) => ({ kind: 'tool', id, name: 'Bash', input: {} })
const text = (t) => ({ kind: 'text', text: t })

test('a live copy opened mid-run takes the disk tail before its first prompt or tool', () => {
  const disk = [user('one'), text('a'), tool('t1'), text('b'), user('two'), tool('t2')]
  // Listening started mid-text: a fragment, then the tool the disk also has.
  const live = [text('b-frag'), user('two'), tool('t2'), text('streaming')]
  const m = mergeTailWithLive(disk, live)
  assert.equal(m.kind, 'merged')
  assert.deepEqual(m.entries, [user('one'), text('a'), tool('t1'), text('b'), user('two'), tool('t2'), text('streaming')])
})

test('the live entry is kept over the disk copy (it may still be pending its echo)', () => {
  const mine = user('two', { echoPending: true })
  const m = mergeTailWithLive([user('one'), user('two')], [mine])
  assert.equal(m.entries[1], mine)
})

test('a repeated prompt aligns on the run of anchors, not the last match', () => {
  const disk = [user('go'), tool('a'), user('go'), tool('b'), user('go'), tool('c')]
  const live = [user('go'), tool('b'), user('go'), tool('c')]
  const m = mergeTailWithLive(disk, live)
  assert.deepEqual(m.entries.map((e) => e.id ?? e.text), ['go', 'a', 'go', 'b', 'go', 'c'])
})

test('the disk tail is all inside the live copy: ask for an older page', () => {
  const live = [user('one'), tool('t1'), user('two'), tool('t2')]
  assert.deepEqual(mergeTailWithLive([user('two'), tool('t2')], live), { kind: 'older' })
})

test('the disk ends before the live copy starts: both, disk first', () => {
  const m = mergeTailWithLive([user('one'), tool('t1')], [user('two'), tool('t2')])
  assert.deepEqual(m.entries, [user('one'), tool('t1'), user('two'), tool('t2')])
})

test('nothing on disk yet: the live copy as it is', () => {
  const live = [user('one')]
  assert.deepEqual(mergeTailWithLive([], live).entries, live)
})

test('a seed from a history window keeps its cursor; a mid-file window cannot seed', () => {
  assert.deepEqual(pagingFromHistory({ cursor: 1200, hasMore: true, hasMoreBelow: false, seedModel: 'm' }), { cursor: 1200, hasMore: true, seedModel: 'm' })
  assert.equal(pagingFromHistory({ cursor: 1200, hasMore: true, hasMoreBelow: true, seedModel: null }), null)
  assert.equal(pagingFromHistory({ cursor: null, hasMore: false, hasMoreBelow: false, seedModel: null }).hasMore, false)
  assert.equal(COMPLETE_PAGING.hasMore, false)
})

test('an older page goes in front, oldest first; the tool index follows', () => {
  const entries = prependPage([user('two'), tool('t2')], [user('one'), tool('t1')])
  assert.deepEqual(entries.map((e) => e.id ?? e.text), ['one', 't1', 'two', 't2'])
  assert.deepEqual([...toolIndexOf(entries)], [['t1', 1], ['t2', 3]])
})

// ── Paging the live copy back to a ⌘F hit ───────────────────────────────────

// A log of `n` records of 1000 bytes, read backwards like `get_run_log_page`
// (at most `limit` records a read); `reads` keeps each read's `before`.
function fakeLog(n) {
  const reads = []
  async function read(before, limit) {
    reads.push(before)
    const end = Math.min(n, Math.ceil(before / 1000))
    const start = Math.max(0, end - limit)
    const records = Array.from({ length: end - start }, (_, k) => `r${start + k}`)
    return { records, cursor: start * 1000, has_more: start > 0 }
  }
  return { read, reads }
}

const placed = { cursor: 2_000_000, hasMore: true, seedModel: 'm' } // the copy holds r2000 on

test('a hit the live copy already holds reads nothing', async () => {
  const log = fakeLog(2080)
  const r = await readLiveBackTo(2_050_000, placed, log.read)
  assert.equal(r.stop, 'loaded')
  assert.deepEqual(r.records, [])
  assert.equal(r.paging, placed)
  assert.deepEqual(log.reads, [])
})

test('a hit above the live copy pages back until its record is in, then stops', async () => {
  const log = fakeLog(2080)
  const r = await readLiveBackTo(1_200_500, placed, log.read)
  assert.equal(r.stop, 'loaded')
  assert.deepEqual(log.reads, [2_000_000, 1_500_000])
  assert.equal(r.records.length, 1000)
  assert.equal(r.records[0], 'r1000')
  assert.equal(r.records.at(-1), 'r1999')
  assert.deepEqual(r.paging, { cursor: 1_000_000, hasMore: true, seedModel: 'm' })
})

test('a hit in the first record pages back to the start of the log', async () => {
  const log = fakeLog(2080)
  const r = await readLiveBackTo(0, placed, log.read)
  assert.equal(r.stop, 'loaded')
  assert.equal(r.records.length, 2000)
  assert.deepEqual(r.paging, { cursor: 0, hasMore: false, seedModel: 'm' })
})

test('a copy with nothing older left reads nothing, whatever the hit says', async () => {
  const log = fakeLog(2080)
  const atStart = { cursor: 2_000_000, hasMore: false, seedModel: null }
  const r = await readLiveBackTo(5_000, atStart, log.read)
  assert.equal(r.stop, 'start')
  assert.deepEqual(r.records, [])
  assert.equal(r.paging, atStart)
  assert.deepEqual(log.reads, [])
})

test('a failed read gives nothing to put in front and keeps the paging', async () => {
  const log = fakeLog(2080)
  const boom = new Error('read log: gone')
  let calls = 0
  const r = await readLiveBackTo(0, placed, (before, limit) => (++calls === 2 ? Promise.reject(boom) : log.read(before, limit)))
  assert.equal(r.stop, 'failed')
  assert.equal(r.error, boom)
  assert.deepEqual(r.records, [])
  assert.equal(r.paging, placed)
})

test('a live copy not placed in its log yet has no paging to read back from', async () => {
  const log = fakeLog(2080)
  assert.equal(await readLiveBackTo(0, null, log.read), null)
  assert.deepEqual(log.reads, [])
})
