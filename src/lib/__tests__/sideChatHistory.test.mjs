// Unit tests for lib/sideChatHistory.ts (a side chat's own log read into its panel).
// Run: node --test src/lib/__tests__/sideChatHistory.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// sideChat.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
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
const { readLogFrom } = await import('../sideChatHistory.ts')
const { sideChatContextLost, sideChatEntries, sideChatVisibleEntries } = await import('../sideChat.ts')

// A forward reader over `pages` (arrays of records): the cursor is a fake byte
// offset that moves 10 per page from `from`.
function pager(pages, from) {
  const calls = []
  const read = async (after) => {
    calls.push(after)
    const i = (after - from) / 10
    return { records: pages[i], cursor: after + 10, has_more: i + 1 < pages.length }
  }
  return { read, calls }
}

test('reads every page past the old 20-page cap, in order, from `from`', async () => {
  const pages = Array.from({ length: 25 }, (_, p) => [`r${p}a`, `r${p}b`])
  const { read, calls } = pager(pages, 7)
  const records = await readLogFrom(read, 7)
  assert.equal(records.length, 50)
  assert.deepEqual(records, pages.flat())
  assert.equal(calls[0], 7)
  assert.equal(calls.length, 25)
})

test('a cursor that does not move ends the read after one page, its records kept', async () => {
  let calls = 0
  const records = await readLogFrom(async (after) => {
    calls++
    return { records: ['x'], cursor: after, has_more: true }
  }, 3)
  assert.deepEqual(records, ['x'])
  assert.equal(calls, 1)
})

test('has_more false on the first page ends the read', async () => {
  let calls = 0
  const records = await readLogFrom(async () => {
    calls++
    return { records: ['a', 'b'], cursor: 99, has_more: false }
  }, 0)
  assert.deepEqual(records, ['a', 'b'])
  assert.equal(calls, 1)
})

const forkLost = '[stderr] --- the forked conversation cannot be continued; it starts afresh (earlier context is not available to the agent) ---'
const user = (text) => JSON.stringify({ type: 'user', message: { role: 'user', content: text } })
const filler = (p) => [user(`q${p}`), '[log:warn] [codex] codex-cli 0.1.0 is older than 0.50.0']

for (const [engine, answer] of [
  ['Claude', JSON.stringify({ type: 'assistant', message: { id: 'msg_9', role: 'assistant', content: [{ type: 'text', text: 'Late answer.' }] }, parent_tool_use_id: null })],
  ['Codex', JSON.stringify({ type: 'assistant', message: { id: 'codex-9', role: 'assistant', content: [{ type: 'text', text: 'Late answer.' }], phase: 'final_answer' } })],
]) {
  test(`${engine}: a context-lost mark and an answer past the old cap still reach the panel`, async () => {
    const pages = Array.from({ length: 24 }, (_, p) => filler(p))
    pages.push([forkLost, user('Late?'), answer])
    const { read } = pager(pages, 0)
    const entries = sideChatEntries(await readLogFrom(read, 0))
    assert.equal(sideChatContextLost(true, entries), true)
    const texts = sideChatVisibleEntries(entries).filter((e) => e.kind === 'text').map((e) => e.text)
    assert.ok(texts.includes('Late answer.'))
  })
}
