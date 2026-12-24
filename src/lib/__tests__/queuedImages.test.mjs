// Pasted images of a queued message are saved to files, and the persisted queue
// keeps their paths instead of base64 (which overflowed localStorage); they are
// read back when the message is sent. Drafts keep their text when the images
// don't fit in storage.
// Run: node --test src/lib/__tests__/queuedImages.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { enqueue, emptyQueue, loadQueuedImages, sanitizeQueue, saveQueuedImages } from '../messageQueue.ts'
import { saveDrafts } from '../chatDraftStorage.ts'

const png = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
const saved = { media_type: 'image/png', path: '/app/pastes/run-1/image-a.png' }
const stored = (images) => ({ items: [{ id: 'm1', draft: { text: 'hi', images, files: [] } }], hold: null })

test('saveQueuedImages: keeps the path of each saved image, not its base64', async () => {
  const calls = []
  const out = await saveQueuedImages([png, saved], async (img) => {
    calls.push(img)
    return '/app/pastes/run-1/image-b.png'
  })
  assert.deepEqual(calls, [png], 'an image already in a file is not saved again')
  assert.deepEqual(out, {
    images: [{ media_type: 'image/png', path: '/app/pastes/run-1/image-b.png' }, saved],
    failed: 0,
  })
  const json = JSON.stringify(enqueue(emptyQueue(), 'm1', { text: 'hi', images: out.images, files: [] }))
  assert.ok(!json.includes(png.data), 'the queue as persisted holds no base64')
})

test('saveQueuedImages: an image that fails to save stays inline and is counted', async () => {
  const warn = console.warn
  console.warn = () => {}
  try {
    const out = await saveQueuedImages([png], async () => { throw new Error('Session not found') })
    assert.deepEqual(out, { images: [png], failed: 1 })
  } finally {
    console.warn = warn
  }
})

test('loadQueuedImages: reads a saved image back; a missing file is left out and counted', async () => {
  const gone = { media_type: 'image/jpeg', path: '/app/pastes/run-1/image-gone.jpg' }
  const warn = console.warn
  console.warn = () => {}
  try {
    const out = await loadQueuedImages([saved, gone, png], async (path) => {
      if (path === saved.path) return 'QUJD'
      throw new Error(`stat ${path}: No such file or directory`)
    })
    assert.deepEqual(out, {
      images: [{ media_type: 'image/png', data: 'QUJD' }, png],
      missing: 1,
    })
  } finally {
    console.warn = warn
  }
})

test('sanitizeQueue: takes the file form and the older base64 form', () => {
  assert.deepEqual(sanitizeQueue(stored([saved]))?.items[0].draft.images, [saved])
  assert.deepEqual(sanitizeQueue(stored([png]))?.items[0].draft.images, [png], 'a queue stored before files')
  // A path wins over leftover data; junk is dropped.
  const mixed = sanitizeQueue(stored([
    { ...saved, data: 'x' },
    { media_type: 'image/png' },
    { media_type: 'image/png', path: '' },
    { path: '/x.png' },
    null,
  ]))
  assert.deepEqual(mixed?.items[0].draft.images, [saved])
  // A message that was only a broken image is not a message.
  assert.equal(sanitizeQueue({ items: [{ id: 'm1', draft: { text: '', images: [{ path: 1 }], files: [] } }] }), null)
})

test('the composer saves images before queuing and reads them back to send', () => {
  const src = readFileSync(new URL('../../components/sessions/useComposerQueue.ts', import.meta.url), 'utf8')
  assert.match(src, /saveQueuedImages\(images,[\s\S]{0,120}'save_pasted_image'/)
  assert.match(src, /queueStore\.enqueue\(runId, \{ \.\.\.draft, images: await savedImages\(runId, draft\.images\) \}, picks\)/)
  assert.match(src, /queuedOutgoing\(item,[\s\S]{0,120}'read_file_base64'/)
  const lib = readFileSync(new URL('../messageQueue.ts', import.meta.url), 'utf8')
  assert.match(lib, /export async function queuedOutgoing\([\s\S]*?loadQueuedImages\(item\.draft\.images, read\)/)
  assert.doesNotMatch(src, /queueStore\.enqueue\(id, draft\)/, 'no raw base64 draft goes to the queue')
})

/** A storage whose `setItem` throws for values longer than `limit`. */
function smallStorage(limit) {
  const m = new Map()
  return {
    m,
    setItem: (k, v) => {
      if (v.length > limit) { const e = new Error('quota'); e.name = 'QuotaExceededError'; throw e }
      m.set(k, v)
    },
  }
}

test('saveDrafts: a draft too large with its images is saved without them', () => {
  const drafts = { r1: { text: 'keep me', images: [{ media_type: 'image/png', data: 'A'.repeat(5000) }], files: [] } }
  const small = smallStorage(1000)
  assert.equal(saveDrafts(small, 'k', drafts), 'textOnly')
  assert.deepEqual(JSON.parse(small.m.get('k')), { r1: { text: 'keep me', images: [], files: [] } })
  assert.equal(drafts.r1.images.length, 1, 'the drafts in memory keep their images')

  const roomy = smallStorage(Infinity)
  assert.equal(saveDrafts(roomy, 'k', drafts), 'saved')
  assert.equal(JSON.parse(roomy.m.get('k')).r1.images.length, 1)

  assert.equal(saveDrafts(smallStorage(5), 'k', drafts), 'failed')
})

test('the drafts store goes through saveDrafts and tells once', () => {
  const src = readFileSync(new URL('../../stores/chatDrafts.ts', import.meta.url), 'utf8')
  assert.match(src, /createDraftStorage\(/)
  assert.match(src, /\.write\(/)
  // The draft storage's write goes through saveDrafts (a call, not its definition).
  const lib = readFileSync(new URL('../chatDraftStorage.ts', import.meta.url), 'utf8')
  assert.match(lib, /=\s*saveDrafts\(/)
  assert.match(src, /told\.has\(result\)/)
  assert.match(src, /'run\.draftImagesNotSaved'/)
})
