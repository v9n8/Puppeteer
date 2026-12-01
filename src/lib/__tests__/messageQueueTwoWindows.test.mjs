// Two windows (two instances of stores/messageQueue) over one shared
// localStorage, with the `storage` event delivered to the other window after
// each successful setItem. A window whose write failed must not, once a write
// works again, wipe another window's queue (loss) or bring back a message the
// other window already sent (duplicate send).
// Loads the real store, its imports rewritten to absolute paths.
// Run: node --test src/lib/__tests__/messageQueueTwoWindows.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'mq-two-windows-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const storeFile = path.join(tmp, 'messageQueue.ts')
fs.writeFileSync(
  storeFile,
  fs.readFileSync(path.join(root, 'src/stores/messageQueue.ts'), 'utf8')
    .replace("'@/lib/messageQueue'", `'${u('src/lib/messageQueue.ts')}'`)
    .replace("'@/lib/messageQueueStorage'", `'${u('src/lib/messageQueueStorage.ts')}'`)
    .replace(/^import type .*$/gm, '')
    .replace("from 'pinia'", `from '${u('node_modules/pinia/dist/pinia.mjs')}'`)
    .replace("from 'vue'", `from '${u('node_modules/vue/index.mjs')}'`),
)
const { createPinia, setActivePinia } = await import(u('node_modules/pinia/dist/pinia.mjs'))

// Shared storage; setItem throws when the value is longer than `budget`.
const stored = new Map()
let budget = Infinity
const listeners = [] // { win, fn }
let writer = null // the window doing the write
globalThis.localStorage = {
  getItem: (k) => (stored.has(k) ? stored.get(k) : null),
  setItem: (k, v) => {
    if (String(v).length > budget) { const e = new Error('quota'); e.name = 'QuotaExceededError'; throw e }
    stored.set(k, String(v))
    for (const l of listeners) if (l.win !== writer) l.fn({ key: k })
  },
}

async function openWindow(name) {
  globalThis.window = { addEventListener: (_type, fn) => listeners.push({ win: name, fn }) }
  setActivePinia(createPinia())
  const { useMessageQueueStore } = await import(`${pathToFileURL(storeFile).href}?${name}`)
  const store = useMessageQueueStore()
  const win = {}
  for (const k of ['enqueue', 'get', 'turnEnded']) {
    win[k] = (...a) => { writer = name; try { return store[k](...a) } finally { writer = null } }
  }
  return win
}

function reset() {
  stored.clear()
  listeners.length = 0
  budget = 10_000
}

const draft = (text, size = 0) => ({ text, images: size ? [{ media_type: 'image/png', data: 'A'.repeat(size) }] : [], files: [] })
const done = { status: 'done', overBudget: false }

test("a window recovering from a failed write keeps the other window's queue", async (t) => {
  t.mock.method(console, 'warn', () => {})
  reset()
  const A = await openWindow('A1')
  const B = await openWindow('B1')
  A.enqueue('X', draft('big', 20_000)) // too large: A keeps X in memory only
  assert.equal(A.get('X').items.length, 1)
  B.enqueue('Y', draft('small'))
  assert.equal(A.get('Y').items.length, 1, 'A still follows B for other runs')
  assert.ok(A.turnEnded('X', done), 'A sends its message')
  assert.equal(B.get('Y').items.length, 1, "B's queued message on Y is still there")
  assert.equal(A.get('Y').items.length, 1)
})

test('a message the other window sent does not come back', async (t) => {
  t.mock.method(console, 'warn', () => {})
  reset()
  const A = await openWindow('A2')
  const B = await openWindow('B2')
  B.enqueue('Y', draft('m3'))
  assert.equal(A.get('Y').items.length, 1)
  A.enqueue('X', draft('big', 20_000)) // A memory-only for X
  assert.equal(B.turnEnded('Y', done)?.draft.text, 'm3')
  A.turnEnded('X', done) // A's write works again
  assert.equal(B.turnEnded('Y', done), null, 'm3 is not sent twice')
  assert.equal(A.get('Y').items.length, 0)
})

test('the run whose write failed survives a reload of storage', async (t) => {
  t.mock.method(console, 'warn', () => {})
  reset()
  const A = await openWindow('A3')
  const B = await openWindow('B3')
  A.enqueue('X', draft('big', 20_000))
  B.enqueue('Y', draft('small')) // the event makes A read storage, which has no X
  assert.equal(A.get('X').items.length, 1, 'X is kept from memory')
  assert.equal(A.turnEnded('X', done)?.draft.text, 'big')
})
