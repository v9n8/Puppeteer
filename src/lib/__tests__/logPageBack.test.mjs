// Unit tests for lib/logPageBack.ts (paging older log records in until a
// target byte offset is loaded, a bounded page per read).
// Run: node --test src/lib/__tests__/logPageBack.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { PAGE_BACK_RECORDS, pageBackStop, readBackTo } from '../logPageBack.ts'

const MB = 1024 * 1024

// A log on disk as record sizes (bytes, newline included), read backwards the
// way `get_run_log_page` does: at most `limit` records and 4 MB per read, but
// always at least one record.
function fakeLog(sizes) {
  const starts = []
  let at = 0
  for (const s of sizes) {
    starts.push(at)
    at += s
  }
  const reads = []
  async function read(before, limit = PAGE_BACK_RECORDS) {
    reads.push(before)
    let i = starts.findIndex((s) => s >= before)
    if (i < 0) i = starts.length
    const records = []
    let bytes = 0
    while (i > 0 && records.length < limit) {
      const size = sizes[i - 1]
      if (records.length && bytes + size > 4 * MB) break
      i--
      bytes += size
      records.unshift(`r${i}`)
    }
    const cursor = i < starts.length ? starts[i] : at
    return { records, cursor, has_more: cursor > 0 }
  }
  return { starts, size: at, read, reads }
}

const tail = (log, records) => ({ cursor: log.starts[log.starts.length - records], hasMore: true })

test('pageBackStop: a target at or after the loaded start is already loaded', () => {
  assert.equal(pageBackStop({ cursor: 100, hasMore: true, pages: 0 }, 100, 10), 'loaded')
  assert.equal(pageBackStop({ cursor: 100, hasMore: true, pages: 0 }, 150, 10), 'loaded')
})

test('pageBackStop: nothing older left stops at the start of the log', () => {
  assert.equal(pageBackStop({ cursor: 100, hasMore: false, pages: 2 }, 50, 10), 'start')
})

test('pageBackStop: the page cap stops before another read', () => {
  assert.equal(pageBackStop({ cursor: 100, hasMore: true, pages: 10 }, 50, 10), 'cap')
})

test('pageBackStop: an unloaded target with older records left asks for another page', () => {
  assert.equal(pageBackStop({ cursor: 100, hasMore: true, pages: 3 }, 50, 10), null)
})

test('readBackTo: pages back by the record clamp and returns the records oldest first', async () => {
  const log = fakeLog(Array(2080).fill(1000))
  const r = await readBackTo(0, tail(log, 80), log.read)
  assert.equal(r.stop, 'loaded')
  assert.equal(r.pages, 4) // 2000 older records, 500 a read
  assert.equal(r.cursor, 0)
  assert.equal(r.hasMore, false)
  assert.equal(r.records.length, 2000)
  assert.equal(r.records[0], 'r0')
  assert.equal(r.records.at(-1), 'r1999')
})

test('readBackTo: big records page by the 4 MB clamp, never the whole log in one read', async () => {
  const log = fakeLog(Array(21).fill(MB))
  const r = await readBackTo(0, tail(log, 1), log.read)
  assert.equal(r.stop, 'loaded')
  assert.equal(r.pages, 5) // 20 MB older, 4 records a read
  assert.deepEqual(r.records, Array.from({ length: 20 }, (_, i) => `r${i}`))
})

test('readBackTo: stops at the first page holding the target, not the start of the log', async () => {
  const log = fakeLog(Array(2080).fill(1000))
  const target = log.starts[1200]
  const r = await readBackTo(target, tail(log, 80), log.read)
  assert.equal(r.stop, 'loaded')
  assert.equal(r.pages, 2)
  assert.ok(r.cursor <= target)
  assert.equal(r.hasMore, true)
  assert.equal(r.records[0], 'r1000')
})

test('readBackTo: each read starts where the previous one ended', async () => {
  const log = fakeLog(Array(1580).fill(1000))
  await readBackTo(0, tail(log, 80), log.read)
  assert.deepEqual(log.reads, [log.starts[1500], log.starts[1000], log.starts[500]])
})

test('readBackTo: a window already at the start of the log reads nothing', async () => {
  const log = fakeLog([10, 10, 10])
  const r = await readBackTo(5, { cursor: 20, hasMore: false }, log.read)
  assert.equal(r.stop, 'start')
  assert.equal(r.pages, 0)
  assert.deepEqual(r.records, [])
  assert.deepEqual(log.reads, [])
})

test('readBackTo: the page cap ends the walk with what was read', async () => {
  const log = fakeLog(Array(2080).fill(1000))
  const r = await readBackTo(0, tail(log, 80), log.read, 2)
  assert.equal(r.stop, 'cap')
  assert.equal(r.pages, 2)
  assert.equal(r.records.length, 1000)
})

test('readBackTo: a failed read stops the walk and reports the error', async () => {
  const log = fakeLog(Array(2080).fill(1000))
  let calls = 0
  const boom = new Error('read log: gone')
  const r = await readBackTo(0, tail(log, 80), (before) => (++calls === 2 ? Promise.reject(boom) : log.read(before)))
  assert.equal(r.stop, 'failed')
  assert.equal(r.error, boom)
  assert.equal(r.pages, 1)
  assert.equal(r.records.length, 500)
})

test('readBackTo: a read that does not move back stops instead of looping', async () => {
  const r = await readBackTo(0, { cursor: 500, hasMore: true }, async () => ({ records: [], cursor: 500, has_more: true }))
  assert.equal(r.stop, 'stalled')
  assert.equal(r.pages, 0)
})

test('readBackTo: asks the reader for the large page size', async () => {
  const limits = []
  const log = fakeLog(Array(600).fill(10))
  await readBackTo(0, tail(log, 80), (before, limit) => {
    limits.push(limit)
    return log.read(before, limit)
  })
  assert.deepEqual(limits, [PAGE_BACK_RECORDS, PAGE_BACK_RECORDS])
  assert.equal(PAGE_BACK_RECORDS, 500)
})
