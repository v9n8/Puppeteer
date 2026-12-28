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
