// Each window (main window, session pop-outs) keeps its own copy of the composer
// drafts over one shared localStorage key: a write must replace only the key it
// changed, and a window must follow the other windows' drafts.
// Run: node --test src/lib/__tests__/chatDraftStorage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createDraftStorage } from '../chatDraftStorage.ts'
import { applyIncomingDrafts } from '../draftPersistQueue.ts'
import { draftsDiffer } from '../draftDiff.ts'

const KEY = 'puppeteer.chatDrafts'
const draft = (text, images = []) => ({ text, images, files: [] })
const png = (n) => ({ media_type: 'image/png', data: 'A'.repeat(n) })

/** A Map-backed storage: `setItem` throws above `limit` chars, `getItem` while `unreadable`. */
function fakeBackend(limit = Infinity) {
  const m = new Map()
  const b = {
    limit,
    unreadable: false,
    m,
    getItem: (k) => {
      if (b.unreadable) throw new Error('unreadable')
      return m.has(k) ? m.get(k) : null
    },
    setItem: (k, v) => {
      const s = String(v)
      if (s.length > b.limit) {
        const e = new Error('quota'); e.name = 'QuotaExceededError'; throw e
      }
      m.set(k, s)
    },
  }
  return b
}
const stored = (b) => JSON.parse(b.m.get(KEY))

test('two windows writing different keys both stay stored', () => {
  const backend = fakeBackend()
  const a = createDraftStorage(backend, KEY)
  const b = createDraftStorage(backend, KEY)
  assert.equal(a.write({ k1: draft('from A') }, 'k1'), 'saved')
  // B loaded before A wrote: its memory has no k1.
  assert.equal(b.write({ k2: draft('from B') }, 'k2'), 'saved')
  assert.deepEqual(stored(backend), { k1: draft('from A'), k2: draft('from B') })
})

test('a key cleared in one window is not written back by the other', () => {
  const backend = fakeBackend()
  const a = createDraftStorage(backend, KEY)
  const b = createDraftStorage(backend, KEY)
  a.write({ k1: draft('old') }, 'k1')
  const memB = { ...b.read() } // B now holds k1 too
  a.write({}, 'k1') // A clears k1
  memB.k2 = draft('b2')
  b.write(memB, 'k2') // memB still has the stale k1
  assert.deepEqual(stored(backend), { k2: draft('b2') })
  a.write({ k3: draft('a3') }, 'k3')
  assert.deepEqual(stored(backend), { k2: draft('b2'), k3: draft('a3') })
})

test('readMerged shows the other window\'s newer draft, not the stale copy here', () => {
  const backend = fakeBackend()
  const a = createDraftStorage(backend, KEY)
  const b = createDraftStorage(backend, KEY)
  a.write({ k1: draft('v1') }, 'k1')
  const memB = { ...b.read() }
  a.write({ k1: draft('v2') }, 'k1')
  assert.deepEqual(b.readMerged(memB), { k1: draft('v2') })
  assert.deepEqual(b.readSynced(memB), { k1: draft('v2') })
})

test('over the quota a write keeps the text, and the images stay in this window', () => {
  const backend = fakeBackend(1000)
  const s = createDraftStorage(backend, KEY)
  const mem = { k1: draft('with image', [png(5000)]), k2: draft('plain') }
  backend.m.set(KEY, JSON.stringify({ k2: draft('plain') }))
  assert.equal(s.write(mem, 'k1'), 'textOnly')
  assert.deepEqual(stored(backend).k1, draft('with image'))
  // k1 is memory-only: reads take it from memory, other keys follow storage.
  backend.m.set(KEY, JSON.stringify({ k1: draft('with image'), k2: draft('changed elsewhere') }))
  const merged = s.readMerged(mem)
  assert.equal(merged.k1.images.length, 1)
  assert.deepEqual(merged.k2, draft('changed elsewhere'))
  // A write that fits again: k1 follows storage again.
  backend.limit = Infinity
  assert.equal(s.write({ k1: draft('small') }, 'k1'), 'saved')
  backend.m.set(KEY, JSON.stringify({ k1: draft('newer elsewhere') }))
  assert.deepEqual(s.readMerged({ k1: draft('small') }), { k1: draft('newer elsewhere') })
})

test('a sync keeps the images held here when another window saved the draft without them', () => {
  const backend = fakeBackend(1000)
  const a = createDraftStorage(backend, KEY)
  const b = createDraftStorage(backend, KEY)
  const quote = { id: 'q1', kind: 'text', excerpt: 'hello' }
  const memB = {
    img: { ...draft('see image', [png(5000)]), quotes: [quote] },
    imgOnly: draft('', [png(10)]),
    other: draft('b other', [png(10)]),
  }
  backend.m.set(KEY, JSON.stringify(memB))
  // A writes over the quota: every stored draft loses its images.
  assert.equal(a.write({ ...a.read(), k1: draft('from A') }, 'k1'), 'textOnly')
  assert.equal(stored(backend).img.images.length, 0)
  const synced = b.readSynced(memB)
  assert.equal(synced.img.images.length, 1, 'same draft without images: images kept')
  assert.equal(synced.imgOnly.images.length, 1, 'an images-only draft is kept too')
  assert.equal(synced.other.images.length, 1)
  assert.deepEqual(synced.k1, draft('from A'))
  // A draft the other window really changed follows storage, images and all.
  backend.limit = Infinity
  a.write({ img: draft('rewritten') }, 'img')
  assert.deepEqual(b.readSynced(memB).img, draft('rewritten'))
  // A draft the other window cleared is gone here too.
  a.write({}, 'imgOnly')
  assert.equal('imgOnly' in b.readSynced(memB), false)
})

test('a quota-stripped copy keeps this window\'s images and is not reported as changed', () => {
  const backend = fakeBackend(1000)
  const a = createDraftStorage(backend, KEY)
  const b = createDraftStorage(backend, KEY)
  const mine = draft('see image', [png(5000)])
  const memB = { x: mine }
  backend.m.set(KEY, JSON.stringify(memB))
  // A writes over the quota: x is stored as its text only.
  assert.equal(a.write({ ...a.read(), k1: draft('from A') }, 'k1'), 'textOnly')
  assert.equal(stored(backend).x.images.length, 0)
  // B's storage event: x stays B's own draft, with its image, and only A's key is new.
  const next = b.readSynced(memB)
  const changed = applyIncomingDrafts(memB, next, () => false, (p, q) => !draftsDiffer(p, q))
  assert.deepEqual(changed, ['k1'])
  assert.equal(memB.x, mine)
  assert.equal(memB.x.images.length, 1)
})

test('a card storage keeps with its side chat origin and without its empty note is not reported as changed', () => {
  const backend = fakeBackend()
  const a = createDraftStorage(backend, KEY)
  const b = createDraftStorage(backend, KEY)
  const mine = { ...draft('with cards'), quotes: [{ id: 'q1', kind: 'text', excerpt: 'from the side chat', origin: 'side_chat', note: '' }] }
  const memB = { x: mine }
  b.write(memB, 'x')
  // Another window writes another key: x comes back as its stored copy, read without the empty note.
  a.write({ ...a.read(), k1: draft('from A') }, 'k1')
  const next = b.readSynced(memB)
  assert.deepEqual(next.x.quotes, [{ id: 'q1', kind: 'text', excerpt: 'from the side chat', origin: 'side_chat' }])
  assert.equal(draftsDiffer(next.x, mine), false)
  const changed = applyIncomingDrafts(memB, next, () => false, (p, q) => !draftsDiffer(p, q))
  assert.deepEqual(changed, ['k1'])
  assert.equal(memB.x, mine, 'the object here is kept')
})

test('the next write that fits puts back the images a quota write left out', () => {
  const backend = fakeBackend()
  const s = createDraftStorage(backend, KEY)
  const mem = { k2: draft('two', [png(100)]) }
  assert.equal(s.write(mem, 'k2'), 'saved')
  backend.limit = 1000
  mem.k1 = draft('one', [png(5000)])
  assert.equal(s.write(mem, 'k1'), 'textOnly')
  assert.equal(stored(backend).k2.images.length, 0, 'the quota write stripped every draft')
  delete mem.k1
  assert.equal(s.write(mem, 'k1'), 'saved')
  assert.equal(stored(backend).k2.images.length, 1)

  // Across windows: B holds k3 with its image, A's quota write strips it,
  // then B's write of another key stores k3's image again.
  const b = createDraftStorage(backend, KEY)
  const memB = { k3: draft('three', [png(100)]) }
  backend.limit = Infinity
  b.write(memB, 'k3')
  backend.limit = 1000
  assert.equal(s.write({ ...s.read(), k1: draft('one', [png(5000)]) }, 'k1'), 'textOnly')
  backend.limit = Infinity
  memB.k4 = draft('four')
  assert.equal(b.write(memB, 'k4'), 'saved')
  assert.equal(stored(backend).k3.images.length, 1)
  // A key another window really changed is not overwritten by the copy here.
  s.write({ k3: draft('three, edited') }, 'k3')
  b.write({ ...memB, k5: draft('five') }, 'k5')
  assert.deepEqual(stored(backend).k3, draft('three, edited'))
})

test('a failed write keeps a cleared key cleared until a write works', () => {
  const backend = fakeBackend()
  const s = createDraftStorage(backend, KEY)
  backend.m.set(KEY, JSON.stringify({ k1: draft('x'), k2: draft('y') }))
  backend.limit = 0
  assert.equal(s.write({ k2: draft('y') }, 'k1'), 'failed')
  assert.deepEqual(stored(backend), { k1: draft('x'), k2: draft('y') }, 'storage unchanged')
  assert.deepEqual(s.readMerged({ k2: draft('y') }), { k2: draft('y') })
  backend.limit = Infinity
  assert.equal(s.write({ k2: draft('y2') }, 'k2'), 'saved')
  assert.deepEqual(stored(backend), { k2: draft('y2') }, 'the cleared key is written as cleared')
})

test('read sanitizes the stored drafts and is null when storage can\'t be read', () => {
  const backend = fakeBackend()
  const s = createDraftStorage(backend, KEY)
  assert.deepEqual(s.read(), {})
  backend.m.set(KEY, '[1]')
  assert.deepEqual(s.read(), {})
  backend.m.set(KEY, JSON.stringify({
    ok: { text: 'hi', images: [{ media_type: 'image/png' }], files: [{ name: 'a', path: '/a' }, 7], extra: 1 },
    empty: { text: '', images: [], files: [] },
    bad: 'nope',
  }))
  assert.deepEqual(s.read(), { ok: { text: 'hi', images: [], files: [{ name: 'a', path: '/a' }] } })
  backend.m.set(KEY, '{not json')
  assert.equal(s.read(), null)
  backend.unreadable = true
  assert.equal(s.read(), null)
  assert.equal(s.readMerged({}), null)
  // Unreadable storage: the write falls back to this window's drafts.
  assert.equal(s.write({ k1: draft('mine') }, 'k1'), 'saved')
  assert.deepEqual(stored(backend), { k1: draft('mine') })
})

test('the stored value stays one JSON object of key to draft', () => {
  const backend = fakeBackend()
  const s = createDraftStorage(backend, KEY)
  const d = { text: 't', images: [png(4)], files: [{ name: 'f', path: '/f' }] }
  s.write({ run1: d }, 'run1')
  assert.equal(backend.m.get(KEY), JSON.stringify({ run1: d }))
})
