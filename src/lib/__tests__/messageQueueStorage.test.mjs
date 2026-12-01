// A failed localStorage write must not lose a queued message: the run that
// write changed stays memory-only until a write works, while every other run
// keeps following storage (other windows' changes).
// Run: node --test src/lib/__tests__/messageQueueStorage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createQueueStorage } from '../messageQueueStorage.ts'

const KEY = 'puppeteer.messageQueues'
const queue = (id, text) => ({ items: [{ id, draft: { text, images: [], files: [] } }], hold: null })

/** A Map-backed storage whose `setItem` throws while `full` is set. */
function fakeBackend() {
  const m = new Map()
  const b = {
    full: false,
    getItem: (k) => (m.has(k) ? m.get(k) : null),
    setItem: (k, v) => {
      if (b.full) {
        const e = new Error('quota'); e.name = 'QuotaExceededError'; throw e
      }
      m.set(k, String(v))
    },
  }
  return b
}

test('a failed write sets unsaved and leaves storage behind memory', (t) => {
  t.mock.method(console, 'warn', () => {})
  const backend = fakeBackend()
  const s = createQueueStorage(backend, KEY)
  s.write({ old: queue('a', 'old') }, 'old')
  assert.equal(s.unsaved, false)

  backend.full = true
  s.write({ old: queue('a', 'old'), 'run-1': queue('b', 'new') }, 'run-1')
  assert.equal(s.unsaved, true)
  // Storage still holds the old state: a reload now would drop run-1.
  assert.deepEqual(Object.keys(s.read()), ['old'])
})

test('the next successful write clears unsaved and syncs again', (t) => {
  t.mock.method(console, 'warn', () => {})
  const backend = fakeBackend()
  const s = createQueueStorage(backend, KEY)
  backend.full = true
  s.write({ 'run-1': queue('b', 'new') }, 'run-1')
  assert.equal(s.unsaved, true)

  backend.full = false
  s.write({ 'run-1': queue('b', 'new') }, 'run-1')
  assert.equal(s.unsaved, false)
  assert.equal(s.read()['run-1'].items[0].draft.text, 'new')
})

test('read sanitizes the stored queues and is null when storage throws', () => {
  const backend = fakeBackend()
  const s = createQueueStorage(backend, KEY)
  backend.setItem(KEY, JSON.stringify({ ok: queue('a', 'hi'), empty: { items: [] }, '': queue('c', 'x') }))
  assert.deepEqual(Object.keys(s.read()), ['ok'])
  backend.setItem(KEY, '[1]')
  assert.deepEqual(s.read(), {})
  const broken = createQueueStorage({ getItem: () => { throw new Error('denied') }, setItem() {} }, KEY)
  assert.equal(broken.read(), null)
})

test('readMerged: other runs follow storage, memory-only runs come from memory', (t) => {
  t.mock.method(console, 'warn', () => {})
  const backend = fakeBackend()
  const s = createQueueStorage(backend, KEY)
  const memory = { x: queue('a', 'big'), y: queue('m3', 'stale') }
  backend.full = true
  s.write(memory, 'x') // x memory-only; storage has nothing
  assert.deepEqual(s.readMerged(memory), { x: memory.x }, 'y is not in storage: another window sent it')

  backend.full = false
  backend.setItem(KEY, JSON.stringify({ y: queue('m4', 'from B') }))
  const merged = s.readMerged(memory)
  assert.equal(merged.x, memory.x)
  assert.equal(merged.y.items[0].draft.text, 'from B')

  // A memory-only run emptied here stays empty, whatever storage still holds.
  backend.setItem(KEY, JSON.stringify({ x: queue('a', 'big') }))
  assert.deepEqual(s.readMerged({}), {})

  // Once a write works nothing is memory-only: storage wins again.
  s.write({}, 'x')
  backend.setItem(KEY, JSON.stringify({ x: queue('z', 'other window') }))
  assert.equal(s.readMerged({ x: memory.x }).x.items[0].draft.text, 'other window')
})

test('readMerged is null when storage cannot be read', () => {
  const broken = createQueueStorage({ getItem: () => { throw new Error('denied') }, setItem() {} }, KEY)
  assert.equal(broken.readMerged({}), null)
})

test('the store reloads through readMerged and names the run it writes', () => {
  const src = readFileSync(new URL('../../stores/messageQueue.ts', import.meta.url), 'utf8')
  const fresh = src.match(/function fresh\(runId: string\): MessageQueue \{([\s\S]*?)\n  \}/)
  assert.ok(fresh, 'fresh() not found')
  assert.match(fresh[1], /storage\.readMerged\(queues\)[\s\S]*replaceAll\(/)
  const onStorage = src.match(/addEventListener\('storage', \(e\) => \{([\s\S]*?)\n  \}\)/)
  assert.ok(onStorage, 'storage event handler not found')
  assert.match(onStorage[1], /storage\.readMerged\(queues\)[\s\S]*replaceAll\(/)
  assert.doesNotMatch(src, /storage\.unsaved/, 'no window-wide skip of storage reads')
  assert.match(src, /storage\.write\(\{ \.\.\.queues \}, runId\)/)
})
