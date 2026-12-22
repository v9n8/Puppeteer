// Leaving a session mid-way stamps its scroll memo with the time and the tail
// mark; reopening restores the old spot only when lib/sessionLanding allows it,
// and a memo it declines is forgotten so the session opens at its latest
// output. Leaving at the bottom forgets the memo; `pagehide` (reload, a closed
// pop-out window) counts as leaving.
// Loads the real useScrollMemory and store, imports rewritten to absolute
// paths, with a fake localStorage, window and scroll element.
// Run: node --test src/lib/__tests__/scrollMemoryLanding.test.mjs
import { test, after, beforeEach } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'scroll-memory-landing-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const pinia = u('node_modules/pinia/dist/pinia.mjs')
const vue = u('node_modules/vue/index.mjs')
const write = (name, src) => { const p = path.join(tmp, name); fs.writeFileSync(p, src); return pathToFileURL(p).href }

const storeFile = write('sessionScroll.ts', fs.readFileSync(path.join(root, 'src/stores/sessionScroll.ts'), 'utf8')
  .replace("from 'pinia'", `from '${pinia}'`))
const memoryFile = write('useScrollMemory.ts', fs.readFileSync(path.join(root, 'src/composables/useScrollMemory.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from 'vue'", `from '${vue}'`)
  .replace("from '@/stores/sessionScroll'", `from '${storeFile}'`)
  .replace("from '@/lib/sessionLanding'", `from '${u('src/lib/sessionLanding.ts')}'`))

const KEY = 'puppeteer.sessionScroll'
const stored = new Map()
globalThis.localStorage = { getItem: (k) => stored.get(k) ?? null, setItem: (k, v) => { stored.set(k, v) } }
const listeners = new Map()
globalThis.window = {
  addEventListener: (t, f) => listeners.set(t, f),
  removeEventListener: (t, f) => { if (listeners.get(t) === f) listeners.delete(t) },
}
globalThis.requestAnimationFrame = (f) => setTimeout(f, 0)
globalThis.ResizeObserver = class { observe() {} disconnect() {} }

const { createPinia, setActivePinia } = await import(pinia)
const { ref } = await import(vue)
const { useScrollMemory } = await import(memoryFile)

const MIN = 60_000
let clock = 1_800_000_000_000
Date.now = () => clock

const entries = [{ kind: 'user', text: 'Fix it' }, { kind: 'text', text: 'Done' }]

function pane() {
  const node = { getBoundingClientRect: () => ({ top: 100 }) }
  return {
    scrollTop: 300,
    children: [],
    getBoundingClientRect: () => ({ top: 0 }),
    querySelector: () => node,
    addEventListener() {},
    removeEventListener() {},
  }
}

let s
beforeEach(() => {
  stored.clear()
  listeners.clear()
  setActivePinia(createPinia())
  s = {
    runId: ref('r1'),
    el: pane(),
    nearBottom: false,
    ready: true,
    tail: [...entries],
    waiting: false,
  }
  s.memory = useScrollMemory({
    runId: s.runId,
    projectId: ref('p1'),
    scrollEl: ref(s.el),
    turns: ref([{ entryIndex: 0, label: 'Fix it' }]),
    loadedTurnOffset: ref(0),
    navTurns: ref([{ label: 'Fix it', offset: 0 }]),
    activeEntryIndex: () => 0,
    isNearBottom: () => s.nearBottom,
    isReady: () => s.ready,
    jumpTo: async () => {},
    tail: () => s.tail,
    waiting: () => s.waiting,
  })
})

const memo = (id = 'r1') => JSON.parse(stored.get(KEY) ?? '{}')[id] ?? null

// Read mid-way (a scroll captured), then leave.
async function readAndLeave() {
  s.memory.schedule()
  s.memory.flush()
  assert.ok(memo(), 'a memo is captured mid-way')
}

test('leaving mid-way stamps the leave time and tail', async () => {
  await readAndLeave()
  assert.equal(memo().leftAt, clock)
  assert.match(memo().leftTail, /^u:[^|]+\|a:[^|]+$/)
})

test('back 2 min later with nothing new: the old spot', async () => {
  await readAndLeave()
  clock += 2 * MIN
  assert.ok(s.memory.peek('r1'))
  assert.equal(await s.memory.restore('r1'), true)
  assert.ok(memo())
})

test('back after 31 min: the latest output, the memo is forgotten', async () => {
  await readAndLeave()
  clock += 31 * MIN
  assert.equal(await s.memory.restore('r1'), false)
  assert.equal(memo(), null)
})

test('the run wrote more since: the latest output, the memo is forgotten', async () => {
  await readAndLeave()
  clock += MIN
  s.tail = [...entries, { kind: 'text', text: 'More' }]
  assert.equal(await s.memory.restore('r1'), false)
  assert.equal(memo(), null)
})

test('the run waits on a permission: the latest output, also at the run switch', async () => {
  await readAndLeave()
  clock += MIN
  s.waiting = true
  assert.equal(s.memory.peek('r1'), null)
  assert.equal(memo(), null)
})

test('an expired memo is dropped at the run switch so the pane pins to the bottom', async () => {
  await readAndLeave()
  clock += 31 * MIN
  assert.equal(s.memory.peek('r1'), null)
  assert.equal(memo(), null)
})

test('an old memo without a leave time opens at the latest output', async () => {
  stored.set(KEY, JSON.stringify({ r1: { projectId: 'p1', turnSeq: 0, turnLabel: 'Fix it', delta: 0, scrollTop: 0, updatedAt: 1 } }))
  assert.equal(s.memory.peek('r1'), null)
  assert.equal(await s.memory.restore('r1'), false)
  assert.equal(memo(), null)
})

test('leaving at the bottom forgets the memo, even without a recent scroll', async () => {
  await readAndLeave()
  s.nearBottom = true
  s.memory.flush()
  assert.equal(memo(), null)
})

test('leaving a mid-file window records the tail seen on opening', async () => {
  await readAndLeave()
  const left = memo().leftTail
  clock += MIN
  assert.equal(await s.memory.restore('r1'), true)
  s.tail = null
  clock += MIN
  s.memory.flush()
  assert.equal(memo().leftTail, left)
  assert.equal(memo().leftAt, clock)
})

test('pagehide (reload, pop-out closed) counts as leaving; dispose removes it', async () => {
  s.memory.schedule()
  listeners.get('pagehide')()
  assert.equal(memo().leftAt, clock)
  s.memory.dispose()
  assert.equal(listeners.has('pagehide'), false)
})

test('opened without a memo, left from a mid-file window, back 2 min later: the old spot', async () => {
  assert.equal(await s.memory.restore('r1'), false)
  // A jump loaded a window that stops short of the end.
  s.tail = null
  await readAndLeave()
  assert.match(memo().leftTail, /^u:[^|]+\|a:[^|]+$/)
  clock += 2 * MIN
  s.tail = [...entries]
  assert.equal(await s.memory.restore('r1'), true)
})

test('the tail seen for another run is never stamped on this one', async () => {
  s.runId.value = 'r2'
  s.tail = [{ kind: 'user', text: 'Other run' }]
  assert.equal(await s.memory.restore('r2'), false)
  s.runId.value = 'r1'
  s.tail = null
  await readAndLeave()
  assert.equal(memo().leftTail, undefined)
})

test('a leave while the pane is not ready records nothing', async () => {
  await readAndLeave()
  const first = memo().leftAt
  clock += MIN
  s.ready = false
  s.memory.flush()
  assert.equal(memo().leftAt, first)
})

test('a leave while a restore is running records nothing', async () => {
  await readAndLeave()
  const first = memo().leftAt
  clock += MIN
  const restoring = s.memory.restore('r1')
  s.memory.flush()
  assert.equal(memo().leftAt, first)
  assert.equal(await restoring, true)
})
