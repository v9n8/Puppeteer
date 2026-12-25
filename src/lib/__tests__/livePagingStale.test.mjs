// A page read for a live copy that a rewind replaced meanwhile (discard, then
// a new session under the same run id) must not land on the new copy.
// Loads the real useLivePaging, imports rewritten to absolute paths.
// Run: node --test src/lib/__tests__/livePagingStale.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { register } from 'node:module'
import { fileURLToPath, pathToFileURL } from 'node:url'

// The lib modules import siblings without an extension (Vite style).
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

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'live-paging-stale-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const file = path.join(tmp, 'useLivePaging.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/components/sessions/useLivePaging.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`)
  .replace(/from '@\/lib\/(\w+)'/g, (_, m) => `from '${u(`src/lib/${m}.ts`)}'`))

globalThis.requestAnimationFrame = (f) => setTimeout(f, 0)
const { ref } = await import(u('node_modules/vue/index.mjs'))
const { useLivePaging } = await import(pathToFileURL(file).href)
const { createCodexContext } = await import(u('src/lib/codexContext.ts'))

const record = (o) => JSON.stringify(o)
const session = () => ({
  entries: [{ kind: 'text', text: 'live' }],
  paging: { cursor: 100, hasMore: true, seedModel: null },
  codexContext: createCodexContext(),
  sawAssistantUsage: true,
})

/** useLivePaging over one run whose page reads wait for `release()`. */
function setup() {
  let release
  const gate = new Promise((r) => { release = r })
  const sessions = new Map([['r1', session()]])
  const writes = []
  const paging = useLivePaging({
    runsStore: {
      runs: [],
      getRunLogPage: async () => {
        await gate
        return { records: [record({ type: 'user', message: { role: 'user', content: 'Go' } })], cursor: 0, has_more: false, preamble: null }
      },
    },
    live: {
      sessions,
      get: (id) => sessions.get(id),
      replaceEntries: (id, e) => { writes.push(id); sessions.get(id).entries = e },
    },
    currentRunId: ref('r1'),
    outputEl: ref(null),
    stickToBottom: ref(true),
    scrollOutputToBottom: () => {},
    pageInitial: 10,
    pageStep: 10,
    history: {},
  })
  return { paging, sessions, writes, release: () => release() }
}

test('control: an earlier page joins the copy it was read for', async () => {
  const h = setup()
  const done = h.paging.showEarlierLive()
  h.release()
  await done
  assert.equal(h.writes.length, 1)
})

test('an earlier page read before a rewind does not land on the new copy', async () => {
  const h = setup()
  const done = h.paging.showEarlierLive()
  const fresh = session()
  h.sessions.set('r1', fresh)
  h.release()
  await done
  assert.equal(h.writes.length, 0)
  assert.deepEqual(fresh.entries.map((e) => e.kind), ['text'])
})

test('control: paging back to a find hit joins the copy it was read for', async () => {
  const h = setup()
  const done = h.paging.showLiveFrom(10)
  h.release()
  assert.equal(await done, true)
  assert.equal(h.writes.length, 1)
})

test('paging back to a find hit across a rewind gives false and writes nothing', async () => {
  const h = setup()
  const done = h.paging.showLiveFrom(10)
  // Let showLiveFrom pass its own session check before the rewind swaps it.
  await new Promise((r) => setTimeout(r, 0))
  const fresh = session()
  h.sessions.set('r1', fresh)
  h.release()
  assert.equal(await done, false)
  assert.equal(h.writes.length, 0)
  assert.deepEqual(fresh.entries.map((e) => e.kind), ['text'])
})
