// Opening a running session after a reload places its live copy in the log
// (`joinLiveTail`) before the scroll memo judges the session's tail. A second
// caller that finds the read already in flight must wait for that read too,
// or it would judge a copy that only holds the events since listening restarted.
// Loads the real useLivePaging, imports rewritten to absolute paths.
// Run: node --test src/lib/__tests__/liveTailJoinWait.test.mjs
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
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'live-tail-join-'))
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

test('a second join while the tail read is in flight waits for that read', async () => {
  let release
  const gate = new Promise((r) => { release = r })
  const s = { entries: [{ kind: 'text', text: 'live' }], paging: null, codexContext: createCodexContext(), sawAssistantUsage: true }
  const sessions = new Map([['r1', s]])
  const paging = useLivePaging({
    runsStore: {
      runs: [],
      getRunLogPage: async () => {
        await gate
        return {
          records: [record({ type: 'user', message: { role: 'user', content: 'Go' } })],
          cursor: 0,
          has_more: false,
          preamble: null,
        }
      },
    },
    live: { sessions, get: (id) => sessions.get(id), replaceEntries: (id, e) => { sessions.get(id).entries = e } },
    currentRunId: ref('r1'),
    outputEl: ref(null),
    stickToBottom: ref(true),
    scrollOutputToBottom: () => {},
    pageInitial: 10,
    pageStep: 10,
    history: {},
  })

  const first = paging.joinLiveTail('r1')
  let secondDone = false
  const second = paging.joinLiveTail('r1').then(() => { secondDone = true })
  await new Promise((r) => setTimeout(r, 20))
  assert.equal(secondDone, false, 'the second join resolved before the tail was read')

  release()
  await second
  assert.notEqual(s.paging, null)
  assert.deepEqual(s.entries.map((e) => e.kind), ['user', 'text'])
  await first
})
