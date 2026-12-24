// Locating a draft quote's message in the log when the user jumps to it.
// Run: node --test src/lib/__tests__/quoteLocate.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { locateQuoteSource } from '../quoteLocate.ts'

const quote = { run_id: 'r1', source_entry_id: 'm1' }
const here = () => true

test('a message the log has is found at its offset', async () => {
  const asked = []
  const found = await locateQuoteSource(quote, 'r1', async (r, m) => { asked.push([r, m]); return 4096 }, here)
  assert.deepEqual(found, { status: 'found', offset: 4096 })
  assert.deepEqual(asked, [['r1', 'm1']])
})

test('a message the log lacks is gone', async () => {
  assert.deepEqual(await locateQuoteSource(quote, 'r1', async () => null, here), { status: 'gone' })
})

test('a quote of another session is gone without asking the log', async () => {
  let asked = 0
  const found = await locateQuoteSource(quote, 'r2', async () => { asked++; return 1 }, here)
  assert.deepEqual(found, { status: 'gone' })
  assert.equal(asked, 0)
})

test('a failed lookup is logged with the run and message, then reads as gone', async (t) => {
  const warn = t.mock.method(console, 'warn', () => {})
  const found = await locateQuoteSource(quote, 'r1', async () => { throw new Error('read log: denied') }, here)
  assert.deepEqual(found, { status: 'gone' })
  assert.equal(warn.mock.callCount(), 1)
  const args = warn.mock.calls[0].arguments
  assert.equal(args[1], 'r1')
  assert.equal(args[2], 'm1')
})

test('the user moved on during the lookup: stale, so the jump stops without a word', async () => {
  assert.deepEqual(await locateQuoteSource(quote, 'r1', async () => 10, () => false), { status: 'stale' })
  // Not found either: still stale, so no "gone" toast lands in the session switched to.
  assert.deepEqual(await locateQuoteSource(quote, 'r1', async () => null, () => false), { status: 'stale' })
})

test('a failed lookup after the user moved on is stale, and still logged', async (t) => {
  const warn = t.mock.method(console, 'warn', () => {})
  const found = await locateQuoteSource(quote, 'r1', async () => { throw new Error('boom') }, () => false)
  assert.deepEqual(found, { status: 'stale' })
  assert.equal(warn.mock.callCount(), 1)
})
