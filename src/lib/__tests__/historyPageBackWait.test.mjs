// A prompt jump above the history window while a scroll-up read is still in
// flight: the jump waits for that read, then pages back from where it left the
// window, instead of replacing the window (which brought "Show newer" back and
// let the late page land in front of the new window, out of order).
// Loads the real useHistoryPageBack, imports rewritten to absolute paths or stubs.
// Run: node --test src/lib/__tests__/historyPageBackWait.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const f = (p) => pathToFileURL(p).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'history-page-back-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const vue = u('node_modules/vue/index.mjs')
const write = (name, src) => { const p = path.join(tmp, name); fs.writeFileSync(p, src); return p }

// One entry per record, a prompt when the record says so.
const parseStub = write('streamEvents.mjs',
  "export function parseStreamLogWindow(records) { return { entries: records.map((r) => ({ kind: r.startsWith('user') ? 'user' : 'text', text: r })) } }")
const file = write('useHistoryPageBack.ts', fs.readFileSync(path.join(root, 'src/components/sessions/useHistoryPageBack.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${vue}'`)
  .replace("from '@/lib/streamEvents'", `from '${f(parseStub)}'`)
  .replace("from '@/lib/logPageBack'", `from '${u('src/lib/logPageBack.ts')}'`))

const { ref } = await import(vue)
const { useHistoryPageBack } = await import(f(file))

test('a prompt jump during a scroll-up read waits for it, then pages back from where it ended', async () => {
  const h = {
    runId: ref('run-1'),
    entries: ref([{ kind: 'user', text: 'user@1000' }]),
    cursor: ref(1000),
    hasMore: ref(true),
    // The scroll-up read (useRunLog `showEarlierHistory`) is in flight.
    loadingMore: ref(true),
    preambleModel: ref(null),
    firstSeq: ref(5),
    el: ref(null),
  }
  const reads = []
  const runsStore = {
    async getRunLogPage(_runId, before) {
      reads.push(before)
      return { records: ['user@0', 'text@100'], cursor: 0, has_more: false }
    },
  }
  const replaced = []
  const { loadTurn } = useHistoryPageBack(runsStore, h, async (offset) => { replaced.push(offset) })

  const jump = loadTurn(0, 0)
  // The scroll-up read lands: its page goes in front and the window now starts at 800.
  await new Promise((r) => setTimeout(r, 10))
  h.entries.value = [{ kind: 'text', text: 'text@800' }, ...h.entries.value]
  h.cursor.value = 800
  h.loadingMore.value = false
  await jump

  assert.deepEqual(replaced, [], 'the window is not replaced')
  assert.deepEqual(reads, [800], 'paging back starts where the scroll-up read left the window')
  assert.deepEqual(h.entries.value.map((e) => e.text), ['user@0', 'text@100', 'text@800', 'user@1000'])
  assert.equal(h.cursor.value, 0)
  assert.equal(h.loadingMore.value, false)
})

test('a prompt jump with no read in flight pages back at once', async () => {
  const h = {
    runId: ref('run-1'), entries: ref([]), cursor: ref(1000), hasMore: ref(true), loadingMore: ref(false),
    preambleModel: ref(null), firstSeq: ref(3), el: ref(null),
  }
  const reads = []
  const runsStore = { async getRunLogPage(_r, before) { reads.push(before); return { records: ['user@0'], cursor: 0, has_more: false } } }
  const replaced = []
  const { loadTurn } = useHistoryPageBack(runsStore, h, async (offset) => { replaced.push(offset) })
  await loadTurn(0, 0)
  assert.deepEqual(replaced, [])
  assert.deepEqual(reads, [1000])
})
