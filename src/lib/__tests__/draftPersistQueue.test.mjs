// Unit tests for lib/draftPersistQueue.ts (chat draft writes wait for a pause in
// typing, per key, with a one-second cap and a flush on demand), plus static wiring
// checks of the drafts store and the places that must flush before another window
// or a reload reads storage.
// Run: node --test src/lib/__tests__/draftPersistQueue.test.mjs
import { test, mock } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const { createPersistQueue, applyIncomingDrafts } = await import('../draftPersistQueue.ts')

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

function withTimers(body) {
  return () => {
    mock.timers.enable({ apis: ['setTimeout'] })
    try {
      body()
    } finally {
      mock.timers.reset()
    }
  }
}

function recorder() {
  const writes = []
  return { writes, queue: createPersistQueue((key) => writes.push(key)) }
}

// --- createPersistQueue -------------------------------------------------------

test('ten edits 50 ms apart write once, 400 ms after the last', withTimers(() => {
  const { writes, queue } = recorder()
  for (let i = 0; i < 10; i++) {
    queue.schedule('a')
    if (i < 9) mock.timers.tick(50)
  }
  mock.timers.tick(399)
  assert.deepEqual(writes, [], 'nothing before the pause is over')
  mock.timers.tick(1)
  assert.deepEqual(writes, ['a'])
  mock.timers.tick(2000)
  assert.deepEqual(writes, ['a'], 'the timers write nothing more')
}))

test('flush writes every pending key once, at that moment', withTimers(() => {
  const { writes, queue } = recorder()
  queue.schedule('a')
  queue.schedule('b')
  queue.schedule('a')
  queue.flush()
  assert.deepEqual(writes, ['a', 'b'])
  mock.timers.tick(2000)
  assert.deepEqual(writes, ['a', 'b'], 'the timers write nothing after a flush')
  queue.flush()
  assert.deepEqual(writes, ['a', 'b'], 'a flush with nothing pending writes nothing')
}))

test('flushKey writes only that key and leaves the others pending', withTimers(() => {
  const { writes, queue } = recorder()
  queue.schedule('a')
  queue.schedule('b')
  assert.equal(queue.isPending('a'), true)
  assert.equal(queue.isPending('b'), true)
  queue.flushKey('a')
  assert.deepEqual(writes, ['a'])
  assert.equal(queue.isPending('a'), false)
  assert.equal(queue.isPending('b'), true)
  queue.flushKey('zz')
  assert.deepEqual(writes, ['a'], 'a key that is not pending is not written')
  mock.timers.tick(400)
  assert.deepEqual(writes, ['a', 'b'])
  assert.equal(queue.isPending('b'), false)
}))

test('flushKey of the last pending key stops the timers', withTimers(() => {
  const { writes, queue } = recorder()
  queue.schedule('a')
  queue.flushKey('a')
  mock.timers.tick(2000)
  assert.deepEqual(writes, ['a'])
}))

test('typing that never pauses still writes about once a second', withTimers(() => {
  const { writes, queue } = recorder()
  for (let t = 0; t < 3000; t += 50) {
    queue.schedule('a')
    if (t === 950) assert.deepEqual(writes, [], 'nothing before the one-second cap')
    mock.timers.tick(50)
    if (t === 950) assert.deepEqual(writes, ['a'], 'the first write comes at the one-second cap')
  }
  assert.ok(writes.length >= 2 && writes.length <= 4, `${writes.length} writes in 3 s, not 60`)
}))

// --- applyIncomingDrafts ------------------------------------------------------

test("another window's drafts never overwrite or delete a key still pending here", () => {
  const memory = { a: 'new', b: 'x', c: 'y' }
  const pending = new Set(['a', 'c', 'e'])
  applyIncomingDrafts(memory, { a: 'old', d: 'z', e: 'stale' }, (k) => pending.has(k))
  assert.deepEqual(memory, { a: 'new', c: 'y', d: 'z' })
})

test('applyIncomingDrafts reports the keys it added, replaced or deleted', () => {
  const memory = { a: 'same', b: 'old', c: 'gone' }
  const changed = applyIncomingDrafts(memory, { a: 'same', b: 'new', d: 'added' }, () => false)
  assert.deepEqual([...changed].sort(), ['b', 'c', 'd'])
  assert.deepEqual(memory, { a: 'same', b: 'new', d: 'added' })
})

test('a key pending here is neither changed nor reported', () => {
  const memory = { a: 'typed here', b: 'kept here' }
  const pending = new Set(['a', 'b'])
  const changed = applyIncomingDrafts(memory, { a: 'from the other window' }, (k) => pending.has(k))
  assert.deepEqual(changed, [])
  assert.deepEqual(memory, { a: 'typed here', b: 'kept here' })
})

test('same-content drafts keep the object here and are not reported', () => {
  const mine = { text: 'hi', n: 1 }
  const memory = { a: mine, b: { text: 'old', n: 2 } }
  const same = (x, y) => x.text === y.text
  const changed = applyIncomingDrafts(memory, { a: { text: 'hi', n: 1 }, b: { text: 'new', n: 2 } }, () => false, same)
  assert.deepEqual(changed, ['b'])
  assert.equal(memory.a, mine, 'the object here is kept')
  assert.equal(memory.b.text, 'new')
})

// --- wiring (source checks) ---------------------------------------------------

test('the drafts store debounces set, writes clear at once and flushes when the window goes', () => {
  const src = read('../../stores/chatDrafts.ts')
  assert.match(src, /addEventListener\('pagehide'/)
  assert.match(src, /addEventListener\('beforeunload'/)
  assert.match(src, /addEventListener\('visibilitychange'/)
  const handler = src.slice(src.indexOf("addEventListener('storage'"))
  assert.match(handler.slice(0, handler.indexOf('\n  })\n')), /isPending/)
  const body = (name) => {
    const from = src.indexOf(`function ${name}(`)
    return src.slice(from, src.indexOf('\n  }\n', from))
  }
  assert.match(body('set'), /queue\.schedule\(key\)/)
  assert.doesNotMatch(body('set'), /persist\(key\)/)
  assert.match(body('clear'), /flushKey\(key\)/)
  assert.match(src, /return \{[^}]*\bflush\b[^}]*\}/)
})

test('a session window opens or docks back only after the drafts are flushed', () => {
  const src = read('../sessionWindow.ts')
  for (const name of ['openSessionWindow', 'openSideChatWindow', 'dockSessionToMain']) {
    const from = src.indexOf(`export async function ${name}(`)
    assert.ok(from >= 0, name)
    const body = src.slice(from, src.indexOf('\n}\n', from))
    const flushAt = body.indexOf('useChatDraftsStore().flush()')
    assert.ok(flushAt >= 0, `${name} flushes`)
    // Main restores the docked run's composer from its own memory: storage must be current first.
    if (body.includes('emit<')) assert.ok(flushAt < body.indexOf('emit<'), `${name} flushes before it emits`)
  }
})

test('the composer flushes on a session switch and when it unmounts', () => {
  assert.match(read('../../components/sessions/useComposerDraft.ts'), /watch\(currentRunId, \(id\) => \{ draftsStore\.flush\(\); restoreDraftFor\(id\) \}/)
  const src = read('../../components/sessions/useRunComposer.ts')
  const unmount = src.slice(src.indexOf('onUnmounted('))
  assert.match(unmount.slice(0, unmount.indexOf('\n  })')), /draftsStore\.flush\(\)/)
})

test("a fork's draft move is written whole", () => {
  assert.match(read('../../components/sessions/useSideChat.ts'), /drafts\.clear\(move\.from\)\n\s*drafts\.flush\(\)/)
})

// A slice of `src` from `from` to the first `end` after it.
const sliceFrom = (src, from, end) => {
  const at = src.indexOf(from)
  assert.ok(at >= 0, from)
  return src.slice(at, src.indexOf(end, at))
}

test('the store bumps the incoming revision only in the storage listener', () => {
  const src = read('../../stores/chatDrafts.ts')
  const handler = sliceFrom(src, "addEventListener('storage'", '\n  })\n')
  assert.match(handler, /incoming\[key\] = /)
  assert.match(handler, /draftsDiffer\(/)
  const body = (name) => sliceFrom(src, `function ${name}(`, '\n  }\n')
  assert.doesNotMatch(body('set'), /incoming/)
  assert.doesNotMatch(body('clear'), /incoming/)
  // Every other `incoming[` of the file is the listener's.
  const rest = src.replace(handler, '')
  assert.doesNotMatch(rest, /incoming\[/)
  assert.match(src, /return \{[^}]*\bincoming\b[^}]*\}/)
})

test("the composer adopts another window's draft for the run on screen", () => {
  const src = read('../../components/sessions/useComposerDraft.ts')
  assert.match(src, /watch\(\s*\(\) => \(currentRunId\.value \? draftsStore\.incoming\[currentRunId\.value\] : undefined\),\s*adoptIncomingDraft,?\s*\)/)
  const adopt = sliceFrom(src, 'function adoptIncomingDraft(', '\n  }\n')
  assert.match(adopt, /editingMessage\.value/)
  assert.match(adopt, /sendingFollowUp\.value/)
  assert.match(adopt, /draftsDiffer\(stored, composerDraft\(\)\)/)
  assert.match(adopt, /applyComposerDraft\(stored\)/)
  assert.doesNotMatch(adopt, /draftsStore\.set/)
  // A bump skipped during a send is taken once the send ends.
  assert.match(src, /watch\(sendingFollowUp, \(busy\) => \{ if \(!busy\) adoptMissedDraft\(\) \}\)/)
})

test('a deferred quote lands after the missed draft is taken', () => {
  const src = read('../../components/sessions/useComposerDraft.ts')
  const take = sliceFrom(src, 'function takeDraftQuote(', '\n  }\n')
  const adoptAt = take.indexOf('adoptMissedDraft()')
  assert.ok(adoptAt >= 0, 'takes the missed draft')
  assert.ok(adoptAt < take.lastIndexOf('addDraftQuote(q)'), 'before the deferred quote')
})

test('drafts are compared only when another window\'s change arrives', () => {
  const composer = read('../../components/sessions/useComposerDraft.ts')
  const persist = sliceFrom(composer, '[followUpInput, pendingImages, pendingFiles, draftQuotes, draftSideChats]', '{ deep: true }')
  assert.doesNotMatch(persist, /draftsDiffer|JSON\.stringify/)
  const store = read('../../stores/chatDrafts.ts')
  const set = sliceFrom(store, 'function set(', '\n  }\n')
  assert.doesNotMatch(set, /draftsDiffer|JSON\.stringify/)
})

test("the store comment says a composer takes another window's change", () => {
  const src = read('../../stores/chatDrafts.ts')
  const doc = src.slice(0, src.indexOf('export interface DraftImage'))
  assert.doesNotMatch(doc, /keeps its own text and writes it\s*\n?\s*\*?\s*back on its next edit/)
  assert.match(doc, /incoming/)
  assert.match(doc, /last edit wins/)
})

test('an edit ends with the stored draft when another window changed it', () => {
  const src = read('../../components/sessions/useComposerEditResend.ts')
  assert.equal(src.split('endEdit(edit, draftsStore.get(edit.runId), draftsDiffer)').length - 1, 2)
  assert.doesNotMatch(src, /endEdit\(edit\)/)
})
