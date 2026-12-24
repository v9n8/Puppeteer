// The shared live-region helper used by the controller composer and the desktop
// RunStatusAnnouncer: a different text is set at once; the same text again is
// emptied and set again after a short pause, so a screen reader reads it again;
// a clear (or unmount) cancels that pending re-set, so a cleared notice never
// comes back.
// Run: node --test src/lib/__tests__/liveAnnounce.test.mjs
import { mock, test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import { announce, clearAnnouncement, REANNOUNCE_DELAY_MS } from '../liveAnnounce.ts'

/** A fake Schedule: callbacks wait until `flush()`; a cancelled one never runs. */
function timers() {
  const queue = []
  return {
    queue,
    schedule: (cb, ms) => { const t = { cb, ms, live: true }; queue.push(t); return () => { t.live = false } },
    live: () => queue.filter((t) => t.live),
    flush: () => queue.splice(0).forEach((t) => t.live && t.cb()),
  }
}

test('announce: a new text on an empty region is set at once, nothing scheduled', () => {
  const f = timers()
  const box = { value: '' }
  announce(box, 'X', f.schedule)
  assert.equal(box.value, 'X')
  assert.equal(f.queue.length, 0)
})

test('announce: the same text again is emptied, then set again after the pause', () => {
  const f = timers()
  const box = { value: 'X' }
  announce(box, 'X', f.schedule)
  assert.equal(box.value, '')
  assert.equal(f.live().length, 1)
  const { ms } = f.live()[0]
  assert.equal(ms, REANNOUNCE_DELAY_MS)
  assert.ok(ms >= 100 && ms <= 150, `pause ${ms} ms is outside 100-150 ms`)
  f.flush()
  assert.equal(box.value, 'X')
})

test('announce: a different text while a re-set is pending wins and cancels it', () => {
  const f = timers()
  const box = { value: 'X' }
  announce(box, 'X', f.schedule)
  announce(box, 'Y', f.schedule)
  assert.equal(box.value, 'Y')
  assert.equal(f.live().length, 0)
  f.flush()
  assert.equal(box.value, 'Y')
})

test('announce: the same text while a re-set is pending keeps exactly one live re-set', () => {
  const f = timers()
  const box = { value: 'X' }
  announce(box, 'X', f.schedule)
  announce(box, 'X', f.schedule)
  assert.equal(box.value, '')
  assert.equal(f.queue.length, 2)
  assert.equal(f.live().length, 1)
  f.flush()
  assert.equal(box.value, 'X')
})

test('clearAnnouncement: a pending re-set never brings the cleared text back', () => {
  const f = timers()
  const box = { value: 'X' }
  announce(box, 'X', f.schedule)
  clearAnnouncement(box)
  assert.equal(box.value, '')
  assert.equal(f.live().length, 0)
  f.flush()
  assert.equal(box.value, '')
  // State is reset: the next notice is a plain new text.
  announce(box, 'X', f.schedule)
  assert.equal(box.value, 'X')
  assert.equal(f.live().length, 0)
})

test('clearAnnouncement on unmount: the region does not change on a later flush; nothing pending is fine', () => {
  const f = timers()
  const box = { value: 'X' }
  announce(box, 'X', f.schedule)
  clearAnnouncement(box)
  f.flush()
  assert.equal(box.value, '')
  const idle = { value: 'Z' }
  assert.doesNotThrow(() => clearAnnouncement(idle))
  assert.equal(idle.value, '')
})

test('announce: a notice written directly before the re-set is not overwritten', () => {
  const f = timers()
  const box = { value: 'X' }
  announce(box, 'X', f.schedule)
  box.value = 'Z'
  f.flush()
  assert.equal(box.value, 'Z')
})

test('announce: each region has its own pending re-set', () => {
  const f = timers()
  const a = { value: 'A' }
  const b = { value: 'B' }
  announce(a, 'A', f.schedule)
  announce(b, 'B', f.schedule)
  clearAnnouncement(b)
  f.flush()
  assert.equal(a.value, 'A')
  assert.equal(b.value, '')
})

function withFakeTimers(body) {
  return () => {
    mock.timers.enable({ apis: ['setTimeout'] })
    try {
      body()
    } finally {
      mock.timers.reset()
    }
  }
}

test('default scheduler: the repeat comes back after REANNOUNCE_DELAY_MS, not before', withFakeTimers(() => {
  const box = { value: 'X' }
  announce(box, 'X')
  mock.timers.tick(REANNOUNCE_DELAY_MS - 1)
  assert.equal(box.value, '')
  mock.timers.tick(1)
  assert.equal(box.value, 'X')
}))

test('default scheduler: clearAnnouncement cancels the real timer', withFakeTimers(() => {
  const box = { value: 'X' }
  announce(box, 'X')
  clearAnnouncement(box)
  mock.timers.tick(REANNOUNCE_DELAY_MS)
  assert.equal(box.value, '')
}))

const SRC = fileURLToPath(new URL('../..', import.meta.url))
const read = (p) => readFileSync(join(SRC, p), 'utf8')

/** Every .ts / .vue / .mjs file under src/, as paths relative to src/. */
function sourceFiles(dir = '') {
  return readdirSync(join(SRC, dir), { withFileTypes: true }).flatMap((e) => {
    const rel = join(dir, e.name)
    if (e.isDirectory()) return e.name === 'node_modules' ? [] : sourceFiles(rel)
    return /\.(ts|vue|mjs)$/.test(e.name) ? [rel] : []
  })
}

test('the old controller-only helper is gone and both announcers use the shared one', () => {
  assert.equal(existsSync(join(SRC, 'controller/liveNotice.ts')), false, 'src/controller/liveNotice.ts still exists')
  const self = fileURLToPath(import.meta.url)
  const importers = sourceFiles()
    .filter((p) => join(SRC, p) !== self)
    .filter((p) => /from\s+['"][^'"]*liveNotice['"]/.test(read(p)))
  assert.deepEqual(importers, [])
  for (const p of ['controller/components/SessionComposer.vue', 'components/sessions/RunStatusAnnouncer.vue']) {
    assert.ok(read(p).includes("from '@/lib/liveAnnounce'"), `${p} does not import @/lib/liveAnnounce`)
  }
})

test('RunStatusAnnouncer: no animation frame, gate and region unchanged, unmount cancels the re-set', () => {
  const sfc = read('components/sessions/RunStatusAnnouncer.vue')
  assert.doesNotMatch(sfc, /requestAnimationFrame|cancelAnimationFrame/)
  const lines = sfc.split('\n').map((l) => l.trim())
  for (const line of [
    'const kind = announceFor(prev ?? null, next)',
    "if (!kind || document.visibilityState !== 'visible' || !document.hasFocus()) return",
    'if (!pass(kind, Date.now())) return',
    'const pass = createAnnounceGate()',
    '<div class="sr-only" role="status" aria-live="polite" aria-atomic="true">{{ message }}</div>',
  ]) assert.ok(lines.includes(line), `missing line: ${line}`)
  assert.ok(sfc.includes('onBeforeUnmount(() => clearAnnouncement(message))'), 'unmount does not cancel the re-set')
})
