// The session scroll memo keeps when the reader left a session and the tail
// mark they left it at. Memos written before that (no leave fields) and
// malformed storage still load without throwing; `markLeft` only stamps a memo
// that exists, and a new capture (`save`) drops the old leave stamp.
// Loads the real store with its pinia import rewritten and a fake localStorage.
// Run: node --test src/lib/__tests__/sessionScrollMemo.test.mjs
import { test, after, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const pinia = pathToFileURL(path.join(root, 'node_modules/pinia/dist/pinia.mjs')).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'session-scroll-memo-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const storeFile = path.join(tmp, 'sessionScroll.ts')
fs.writeFileSync(
  storeFile,
  fs.readFileSync(path.join(root, 'src/stores/sessionScroll.ts'), 'utf8').replace("from 'pinia'", `from '${pinia}'`),
)

const KEY = 'puppeteer.sessionScroll'
const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }

const { createPinia, setActivePinia } = await import(pinia)
const { useSessionScrollStore } = await import(pathToFileURL(storeFile).href)

const memo = (extra = {}) => ({
  projectId: 'p1', turnSeq: 3, turnOffset: 120, turnLabel: 'Fix it', delta: 12, scrollTop: 400, updatedAt: 1000, ...extra,
})
const put = (obj) => stored.set(KEY, typeof obj === 'string' ? obj : JSON.stringify(obj))
const raw = () => JSON.parse(stored.get(KEY))

let store
beforeEach(() => {
  stored.clear()
  setActivePinia(createPinia())
  store = useSessionScrollStore()
})

test('an old memo without leave fields loads, with no leave time or tail', () => {
  put({ r1: memo() })
  const m = store.get('r1')
  assert.equal(m.turnSeq, 3)
  assert.equal(m.leftAt, undefined)
  assert.equal(m.leftTail, undefined)
})

test('valid leave fields load as they were written', () => {
  put({ r1: memo({ leftAt: 5000, leftTail: 'u:1|a:2' }) })
  assert.equal(store.get('r1').leftAt, 5000)
  assert.equal(store.get('r1').leftTail, 'u:1|a:2')
})

test('malformed leave fields are dropped, the memo still loads', () => {
  put({
    a: memo({ leftAt: 'x', leftTail: 42 }),
    b: memo({ leftAt: null, leftTail: 'x'.repeat(600) }),
    c: memo({ leftAt: Infinity }),
  })
  for (const id of ['a', 'b', 'c']) {
    assert.equal(store.get(id).turnSeq, 3)
    assert.equal(store.get(id).leftAt, undefined)
    assert.equal(store.get(id).leftTail, undefined)
  }
})

test('a leave time that reads back as Infinity is dropped', () => {
  put(`{"r1":${JSON.stringify(memo()).slice(0, -1)},"leftAt":1e999,"leftTail":"u:1"}}`)
  assert.equal(store.get('r1').turnSeq, 3)
  assert.equal(store.get('r1').leftAt, undefined)
  assert.equal(store.get('r1').leftTail, 'u:1')
})

test('malformed storage never throws', () => {
  put('{not json')
  assert.equal(store.get('r1'), null)
  put([1, 2])
  assert.equal(store.get('r1'), null)
  put({ r1: 'nope', r2: null, r3: memo({ turnSeq: 'x' }) })
  assert.equal(store.get('r1'), null)
  assert.equal(store.get('r2'), null)
  assert.equal(store.get('r3'), null)
  assert.doesNotThrow(() => store.markLeft('r1', 1, 'u:1'))
})

test('markLeft on a session without a memo does nothing', () => {
  put({ r1: memo() })
  store.markLeft('r2', 5000, 'u:1')
  assert.equal(store.get('r2'), null)
  assert.deepEqual(Object.keys(raw()), ['r1'])
})

test('markLeft stamps only the leave fields of an existing memo', () => {
  put({ r1: memo() })
  store.markLeft('r1', 5000, 'u:1|a:2')
  assert.deepEqual(raw().r1, memo({ leftAt: 5000, leftTail: 'u:1|a:2' }))
})

test('markLeft with no tail clears the stored tail', () => {
  put({ r1: memo({ leftAt: 10, leftTail: 'u:1' }) })
  store.markLeft('r1', 5000, null)
  const m = raw().r1
  assert.equal(m.leftAt, 5000)
  assert.equal('leftTail' in m, false)
  assert.equal(m.updatedAt, 1000)
})

test('a new capture drops the old leave stamp', () => {
  put({ r1: memo() })
  store.markLeft('r1', 5000, 'u:1')
  const rest = memo()
  delete rest.updatedAt
  store.save('r1', rest)
  const m = store.get('r1')
  assert.equal(m.leftAt, undefined)
  assert.equal(m.leftTail, undefined)
})
