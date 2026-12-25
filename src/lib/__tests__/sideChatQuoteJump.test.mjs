// A quote brought back from the side chat leads to its answer in the side chat
// panel (useSideChatQuoteJump): a tab not found changes nothing but a toast, a
// session switched or a tab changed while it waits stops it without a word, and
// an answer no longer in the log says the source is gone.
// Loads the real composable, imports rewritten to absolute paths, with fake
// panel state, toast, document and animation frame.
// Run: node --test src/lib/__tests__/sideChatQuoteJump.test.mjs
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
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'side-chat-quote-jump-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const file = path.join(tmp, 'useSideChatQuoteJump.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/components/sessions/useSideChatQuoteJump.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`)
  .replace(/from '@\/lib\/(\w+)'/g, (_, m) => `from '${u(`src/lib/${m}.ts`)}'`))

// `onFrame` runs inside the next animation frame, before the composable's own callback.
let onFrame = null
globalThis.requestAnimationFrame = (f) => setTimeout(() => { onFrame?.(); onFrame = null; f() }, 0)
globalThis.CSS = { escape: (s) => s }
const { ref } = await import(u('node_modules/vue/index.mjs'))
const { useSideChatQuoteJump } = await import(pathToFileURL(file).href)
// After Vue loads: its DOM renderer probes a real document on import.
let logRoot = null
globalThis.document = { getElementById: () => logRoot }

const quote = { id: 'q1', kind: 'entry', excerpt: 'answer', run_id: 'side-1', source_entry_id: 'm9', block_index: 0, start_offset: 0, end_offset: 0 }

/** A main session `main-1` whose panel has tabs a (side-1) and b (side-2), b shown and hidden. */
function setup({ onList, onRead, isSessionWindow = false, panelHere = true } = {}) {
  const st = {
    visible: false, activeKey: 'b', focusSeq: 0,
    tabs: [{ key: 'a', side: { id: 'side-1' } }, { key: 'b', side: { id: 'side-2' } }],
  }
  const currentRunId = ref('main-1')
  const state = ref(st)
  const side = ref(st.tabs[1].side)
  const toasts = []
  const jump = useSideChatQuoteJump(
    { t: (k) => k, toast: { error: (m) => toasts.push(m) }, currentRunId, isSessionWindow },
    {
      state,
      side,
      panelHere,
      loadedOrToast: async () => (onList ? onList({ currentRunId, st }) : st),
      historyRead: async () => {
        // As provideSideChat's watch: the shown side chat follows the active tab.
        side.value = st.tabs.find((it) => it.key === st.activeKey)?.side ?? null
        if (onRead) onRead({ currentRunId, side, st })
      },
    },
  )
  return { jump, st, currentRunId, side, toasts }
}

/** A log root holding the quoted block of message `m9`, or nothing. */
function logWith(found) {
  const host = { scrolled: 0, getAttribute: () => '0', classList: { add() {}, remove() {} }, scrollIntoView() { this.scrolled++ } }
  return { host, root: { querySelectorAll: () => (found ? [host] : []) } }
}

test('a tab not found: one "source gone" toast and the panel stays as it was', async () => {
  const s = setup()
  await s.jump.jumpToSideChatQuote('side-9', { ...quote, run_id: 'side-9' })
  assert.deepEqual(s.toasts, ['streamLog.quotes.sourceGone'])
  assert.equal(s.st.activeKey, 'b')
  assert.equal(s.st.visible, false)
  assert.equal(s.st.focusSeq, 0)
  assert.equal(s.jump.quoteReveal.value, null)
})

test('the tabs could not be listed: no second toast (the list one was shown), nothing changes', async () => {
  const s = setup({ onList: () => null })
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.deepEqual(s.toasts, [])
  assert.equal(s.st.activeKey, 'b')
  assert.equal(s.jump.quoteReveal.value, null)
})

test('the session switched while the tabs were listed: stops, no toast, no tab selected', async () => {
  const s = setup({ onList: ({ currentRunId, st }) => { currentRunId.value = 'main-2'; return st } })
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.deepEqual(s.toasts, [])
  assert.equal(s.st.activeKey, 'b')
  assert.equal(s.st.visible, false)
  assert.equal(s.jump.quoteReveal.value, null)
})

test('the session switched while the tab\'s log was read: stops before the reveal', async () => {
  const { host, root } = logWith(true)
  logRoot = root
  const s = setup({ onRead: ({ currentRunId }) => { currentRunId.value = 'main-2' } })
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.deepEqual(s.toasts, [])
  assert.equal(s.jump.quoteReveal.value, null)
  assert.equal(host.scrolled, 0)
})

test('another tab was picked while the log was read: stops before the reveal', async () => {
  const { host, root } = logWith(true)
  logRoot = root
  const s = setup({ onRead: ({ side, st }) => { st.activeKey = 'b'; side.value = st.tabs[1].side } })
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.deepEqual(s.toasts, [])
  assert.equal(s.jump.quoteReveal.value, null)
  assert.equal(host.scrolled, 0)
})

test('the session switched during the last frame: no search, no toast, no scroll', async () => {
  const { host, root } = logWith(true)
  logRoot = root
  const s = setup()
  onFrame = () => { s.currentRunId.value = 'main-2' }
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.deepEqual(s.toasts, [])
  assert.equal(host.scrolled, 0)
})

test('the answer is not in the tab\'s log: the tab shows and a "source gone" toast says why', async () => {
  logRoot = logWith(false).root
  const s = setup()
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.equal(s.st.activeKey, 'a')
  assert.equal(s.st.visible, true)
  assert.deepEqual(s.toasts, ['streamLog.quotes.sourceGone'])
})

test('the answer is there: its tab shows, its steps unfold and it is scrolled to', async () => {
  const { host, root } = logWith(true)
  logRoot = root
  const s = setup()
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.equal(s.st.activeKey, 'a')
  assert.equal(s.st.visible, true)
  assert.equal(s.st.focusSeq, 1)
  assert.equal(s.jump.quoteReveal.value?.id, 'm9')
  assert.deepEqual(s.toasts, [])
  assert.equal(host.scrolled, 1)
})

test('the side chat\'s own window holds the panel: the answer flashes there', async () => {
  const { host, root } = logWith(true)
  logRoot = root
  const s = setup({ isSessionWindow: true, panelHere: true })
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.equal(s.st.activeKey, 'a')
  assert.equal(s.jump.quoteReveal.value?.id, 'm9')
  assert.equal(host.scrolled, 1)
})

test('a session pop-out has no panel: nothing changes, no toast', async () => {
  const { host, root } = logWith(true)
  logRoot = root
  const s = setup({ isSessionWindow: true, panelHere: false })
  await s.jump.jumpToSideChatQuote('side-1', quote)
  assert.equal(s.st.activeKey, 'b')
  assert.deepEqual(s.toasts, [])
  assert.equal(host.scrolled, 0)
})
