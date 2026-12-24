// Reaching a quote's source in the live pane when its message is not loaded:
// whether the draft link may lead there, the page-back, the session's jump
// (routing, landing, one paged jump per session), and the real composables
// (useLiveQuoteJump over useQuoteSources) on plain refs and fixtures.
// Run: node --test src/lib/__tests__/liveQuoteJump.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { register } from 'node:module'

const src = new URL('../../', import.meta.url).href
register('data:text/javascript,' + encodeURIComponent(`
  export async function resolve(spec, ctx, next) {
    if (spec.startsWith('@/')) spec = ${JSON.stringify(src)} + spec.slice(2)
    if ((spec.startsWith('.') || spec.startsWith('file:')) && !/\\.([cm]?[jt]s|json)$/.test(spec)) {
      return next(spec + '.ts', ctx)
    }
    return next(spec, ctx)
  }
`))
const { ref } = await import('vue')
const { liveQuoteJumper, pageLiveToQuote, quoteSourceLoadable } = await import('../liveQuoteJump.ts')
const { draftQuoteLink } = await import('../quote.ts')
const { useLiveQuoteJump } = await import('../../components/sessions/useLiveQuoteJump.ts')
const { useQuoteSources } = await import('../../components/sessions/useQuoteSources.ts')

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

const flag = (value) => ({ value })
const pane = (over = {}) => ({
  isViewingHistory: flag(false), historyHasMore: flag(false), historyHasMoreBelow: flag(false),
  liveHasMore: flag(false), liveLoadingMore: flag(false),
  ...Object.fromEntries(Object.entries(over).map(([k, v]) => [k, flag(v)])),
})

test('quoteSourceLoadable: the live copy with older records unloaded, or still placing them, can load the message', () => {
  assert.equal(quoteSourceLoadable(pane({ liveHasMore: true })), true)
  assert.equal(quoteSourceLoadable(pane({ liveLoadingMore: true })), true)
  // The live copy holds the whole log: nothing left to load.
  assert.equal(quoteSourceLoadable(pane()), false)
  // History paging does not count in live view.
  assert.equal(quoteSourceLoadable(pane({ historyHasMore: true, historyHasMoreBelow: true })), false)
})

test('quoteSourceLoadable: the history pane reads its own window, not the live copy', () => {
  assert.equal(quoteSourceLoadable(pane({ isViewingHistory: true, historyHasMore: true })), true)
  assert.equal(quoteSourceLoadable(pane({ isViewingHistory: true, historyHasMoreBelow: true })), true)
  assert.equal(quoteSourceLoadable(pane({ isViewingHistory: true, liveHasMore: true, liveLoadingMore: true })), false)
})

test('a draft entry quote off screen in live view leads to its message while the copy has more, else it is gone', () => {
  const entry = { id: 'q1', kind: 'entry', excerpt: 'x', run_id: 'r1', source_entry_id: 'm1', block_index: 0, start: 0, end: 1 }
  const off = () => false
  assert.equal(draftQuoteLink(entry, off, quoteSourceLoadable(pane({ liveHasMore: true }))).to, 'message')
  assert.equal(draftQuoteLink(entry, off, quoteSourceLoadable(pane({ liveLoadingMore: true }))).to, 'message')
  assert.deepEqual(draftQuoteLink(entry, off, quoteSourceLoadable(pane())), { to: 'none', reason: 'gone' })
})

const draft = { kind: 'entry', run_id: 'r1', source_entry_id: 'm1', source_offset: null, pending: true }
const sent = { kind: 'entry', run_id: 'r1', source_entry_id: 'm1', source_offset: 2048 }

// The page-back's moves, recorded; each answer can be set per test.
function io({ located = 4096, loaded = true, live = () => true } = {}) {
  const calls = { locate: [], walk: [] }
  return {
    calls,
    io: {
      locate: async (r, m) => { calls.locate.push([r, m]); return located },
      showLiveFrom: async (offset) => { calls.walk.push(offset); return loaded },
      stillLive: live,
    },
  }
}

test('pageLiveToQuote: a draft quote is located, then the copy pages back to that offset', async () => {
  const { calls, io: moves } = io()
  assert.equal(await pageLiveToQuote(draft, 'r1', moves), 'loaded')
  assert.deepEqual(calls.locate, [['r1', 'm1']])
  assert.deepEqual(calls.walk, [4096])
})

test('pageLiveToQuote: a sent quote pages back to its own offset without asking the log', async () => {
  const { calls, io: moves } = io()
  assert.equal(await pageLiveToQuote(sent, 'r1', moves), 'loaded')
  assert.deepEqual(calls.locate, [])
  assert.deepEqual(calls.walk, [2048])
})

test('pageLiveToQuote: a draft quote the log lacks is gone, nothing is loaded', async () => {
  const { calls, io: moves } = io({ located: null })
  assert.equal(await pageLiveToQuote(draft, 'r1', moves), 'gone')
  assert.deepEqual(calls.walk, [])
})

test('pageLiveToQuote: a quote of another session is gone without reading anything', async () => {
  for (const q of [draft, sent]) {
    const { calls, io: moves } = io()
    assert.equal(await pageLiveToQuote(q, 'r2', moves), 'gone')
    assert.deepEqual(calls, { locate: [], walk: [] })
  }
})

test('pageLiveToQuote: a sent quote without an offset is gone without reading anything', async () => {
  const { calls, io: moves } = io()
  assert.equal(await pageLiveToQuote({ ...sent, source_offset: null }, 'r1', moves), 'gone')
  assert.deepEqual(calls, { locate: [], walk: [] })
})

test('pageLiveToQuote: a walk that stops short is gone, logged once with the run, message and offset', async (t) => {
  const warn = t.mock.method(console, 'warn', () => {})
  const { io: moves } = io({ loaded: false })
  assert.equal(await pageLiveToQuote(sent, 'r1', moves), 'gone')
  assert.equal(warn.mock.callCount(), 1)
  assert.deepEqual(warn.mock.calls[0].arguments.slice(1), ['r1', 'm1', 2048])
})

test('pageLiveToQuote: the user moved on during the lookup: stale, no walk', async () => {
  const { calls, io: moves } = io({ live: () => false })
  assert.equal(await pageLiveToQuote(draft, 'r1', moves), 'stale')
  assert.deepEqual(calls.walk, [])
})

test('pageLiveToQuote: the user moved on during the walk: stale, nothing logged', async (t) => {
  const warn = t.mock.method(console, 'warn', () => {})
  let walked = false
  const { io: moves } = io({ loaded: false, live: () => !walked })
  const walk = moves.showLiveFrom
  moves.showLiveFrom = async (offset) => { const r = await walk(offset); walked = true; return r }
  assert.equal(await pageLiveToQuote(sent, 'r1', moves), 'stale')
  assert.equal(warn.mock.callCount(), 0)
})

// The session's jump over recorded moves. `walk` answers showLiveFrom and may
// change the state meanwhile (session switch, history view, a slow read).
function jumper({ state = {}, shown = () => false, walk = async () => true, located = 4096 } = {}) {
  const calls = { jump: [], walk: [], locate: [], gone: 0 }
  const d = {
    currentRunId: { value: 'r1' },
    pane: pane({ liveHasMore: true, ...state }),
    shownHasMessage: (id) => shown(id),
    locate: async (r, m) => { calls.locate.push([r, m]); return located },
    showLiveFrom: async (offset) => { calls.walk.push(offset); return walk(offset, d) },
    jumpToQuote: async (q) => { calls.jump.push(q) },
    sourceGone: () => { calls.gone++ },
  }
  return { calls, d, jump: liveQuoteJumper(d) }
}

test('session jump: what the live copy cannot page in goes straight to the log\'s own jump', async () => {
  const cases = [
    ['a prompt quote', { kind: 'prompt', run_id: 'r1', prompt_offset: 8, source_offset: 8 }, {}],
    ['a text quote', { kind: 'text', run_id: 'r1', source_entry_id: null, source_offset: null }, {}],
    ['history view', sent, { state: { isViewingHistory: true } }],
    // The history pane loads its own window (useQuoteSources), never the live walk.
    ['history view with more history', sent, { state: { isViewingHistory: true, historyHasMore: true } }],
    ['a message on screen', sent, { shown: (id) => id === 'm1' }],
    ['a copy holding the whole log', draft, { state: { liveHasMore: false } }],
  ]
  for (const [name, q, opts] of cases) {
    const { calls, jump } = jumper(opts)
    await jump(q)
    assert.deepEqual(calls.jump, [q], name)
    assert.deepEqual(calls.walk, [], name)
    assert.deepEqual(calls.locate, [], name)
    assert.equal(calls.gone, 0, name)
  }
  const { calls, d, jump } = jumper()
  d.currentRunId.value = null
  await jump(sent)
  assert.deepEqual([calls.jump, calls.walk], [[sent], []], 'no session on screen')
})

test('session jump: a sent quote off screen is paged in, then landed by the log\'s jump, once', async () => {
  const { calls, jump } = jumper()
  await jump(sent)
  assert.deepEqual(calls.walk, [2048])
  assert.deepEqual(calls.locate, [])
  assert.deepEqual(calls.jump, [sent])
  assert.equal(calls.gone, 0)
})

test('session jump: a draft quote is located first; the copy\'s first placement read counts as more to load', async () => {
  const { calls, jump } = jumper({ state: { liveHasMore: false, liveLoadingMore: true } })
  await jump(draft)
  assert.deepEqual(calls.locate, [['r1', 'm1']])
  assert.deepEqual(calls.walk, [4096])
  assert.deepEqual(calls.jump, [draft])
})

test('session jump: a message the log lacks, or a walk that stops short, says the source is gone', async (t) => {
  t.mock.method(console, 'warn', () => {})
  for (const opts of [{ located: null }, { walk: async () => false }]) {
    const { calls, jump } = jumper(opts)
    await jump(draft)
    assert.equal(calls.gone, 1)
    assert.deepEqual(calls.jump, [])
  }
})

test('session jump: switching session or entering history view mid-walk stops without a word', async () => {
  const moves = [
    (d) => { d.currentRunId.value = 'r2' },
    (d) => { d.pane.isViewingHistory = flag(true) },
  ]
  for (const move of moves) {
    const { calls, jump } = jumper({ walk: async (_o, d) => { move(d); return true } })
    await jump(sent)
    assert.deepEqual(calls.jump, [])
    assert.equal(calls.gone, 0)
  }
})

test('session jump: one paged jump per session at a time; another session is not blocked; the lock is released', async () => {
  // Each walk waits until the test lets it finish, by offset.
  const finish = new Map()
  const { calls, d, jump } = jumper({ walk: (o) => new Promise((resolve) => { finish.set(o, resolve) }) })
  const r1Sent = sent
  const r2Sent = { ...sent, run_id: 'r2', source_offset: 64 }
  const first = jump(r1Sent)
  await jump(r1Sent)
  await jump({ ...draft, source_entry_id: 'm2' })
  assert.deepEqual(calls.walk, [2048], 'a repeat click while walking is dropped')
  assert.deepEqual(calls.locate, [])
  assert.equal(calls.gone, 0)
  // The session switched from keeps its walk; this one jumps at once.
  d.currentRunId.value = 'r2'
  const second = jump(r2Sent)
  assert.deepEqual(calls.walk, [2048, 64])
  // The walk of the session left ends: it must not free this session's lock.
  finish.get(2048)(true)
  await first
  void jump(r2Sent)
  assert.deepEqual(calls.walk, [2048, 64], 'still one walk in this session')
  finish.get(64)(true)
  await second
  d.currentRunId.value = 'r1'
  const again = jump(r1Sent)
  assert.deepEqual(calls.walk, [2048, 64, 2048], 'released after the walk')
  finish.get(2048)(true)
  await again
  const gone = jumper({ located: null })
  await gone.jump(draft)
  await gone.jump(draft)
  assert.equal(gone.calls.locate.length, 2, 'released after a gone')
})

// The real composables: useLiveQuoteJump over useQuoteSources, on refs.
globalThis.requestAnimationFrame ??= (cb) => { cb(0); return 0 }

function session({ history = false, liveHasMore = true, walk = async () => true } = {}) {
  const toasts = []
  const shown = new Set()
  const core = {
    currentRunId: ref('r1'),
    runsStore: { locateRunMessage: async () => 4096 },
    toast: { error: (m) => toasts.push(m) },
    t: (k) => k,
  }
  const log = {
    shownHasMessage: (id) => shown.has(id),
    isViewingHistory: ref(history), historyHasStream: ref(false), historyHasMore: ref(false), historyHasMoreBelow: ref(false),
    liveHasMore: ref(liveHasMore), liveLoadingMore: ref(false),
    firstLoadedSeq: ref(0), navTurns: ref([]), sessionTurns: ref([]), promptTurns: ref([]), loadedTurnOffset: ref(0),
    turnScrollEl: ref(null), stickToBottom: ref(true),
    jumpToHistoryOffset: async () => {}, turnAnchor: () => null, loadSessionTurns: async () => {}, jumpToSessionTurn: async () => {},
  }
  const walks = []
  log.showLiveFrom = async (offset) => { walks.push(offset); return walk({ core, log, shown }) }
  const sources = useQuoteSources(core, log)
  log.jumpToQuote = sources.jumpToQuote
  const { jumpToQuote } = useLiveQuoteJump(core, log)
  return { toasts, walks, sources, jumpToQuote }
}

test('composables: a message paged into the live copy is revealed for the flash', async () => {
  for (const [q, offset] of [[sent, 2048], [draft, 4096]]) {
    const s = session({ walk: async ({ shown }) => { shown.add('m1'); return true } })
    await s.jumpToQuote(q)
    assert.deepEqual(s.walks, [offset])
    assert.equal(s.sources.quoteReveal.value?.id, 'm1')
    assert.deepEqual(s.toasts, [])
  }
})

test('composables: paged in yet still not shown (an outdated offset) says the source is gone', async () => {
  const s = session()
  await s.jumpToQuote(sent)
  assert.deepEqual(s.walks, [2048])
  assert.deepEqual(s.toasts, ['streamLog.quotes.sourceGone'])
  assert.equal(s.sources.quoteReveal.value, null)
})

test('composables: a walk that stops short says the source is gone', async (t) => {
  t.mock.method(console, 'warn', () => {})
  const s = session({ walk: async () => false })
  await s.jumpToQuote(sent)
  assert.deepEqual(s.toasts, ['streamLog.quotes.sourceGone'])
})

test('composables: a message not shown is gone in either view, with no paging outside live view', async () => {
  for (const opts of [{ history: true }, { liveHasMore: false }]) {
    const s = session(opts)
    await s.jumpToQuote(sent)
    assert.deepEqual(s.walks, [])
    assert.deepEqual(s.toasts, ['streamLog.quotes.sourceGone'])
  }
})

test('composables: switching session or entering history view mid-walk stops without a word', async () => {
  const moves = [({ core }) => { core.currentRunId.value = 'r2' }, ({ log }) => { log.isViewingHistory.value = true }]
  for (const move of moves) {
    const s = session({ walk: async (st) => { st.shown.add('m1'); move(st); return true } })
    await s.jumpToQuote(sent)
    assert.deepEqual(s.toasts, [])
    assert.equal(s.sources.quoteReveal.value, null)
  }
})

// Anchored to whole lines, so a commented-out line does not count.
test('the session and the composer use the live jump and its loadable rule; useRunLog is untouched', () => {
  const session = read('../../components/sessions/useRunSession.ts')
  assert.match(session, /^ {2}const liveQuotes = useLiveQuoteJump\(core, log\)$/m)
  assert.match(session, /^ {4}jumpToQuote: liveQuotes\.jumpToQuote,$/m)
  assert.match(read('../../components/sessions/RunComposer.vue'),
    /^ {2}const moreLoadable = quoteSourceLoadable\(\{ isViewingHistory, historyHasMore, historyHasMoreBelow, liveHasMore, liveLoadingMore \}\)$/m)
  assert.doesNotMatch(read('../../components/sessions/useRunLog.ts'), /liveQuoteJump|useLiveQuoteJump/)
})

test('the "not loaded, open the history" message is gone from en and vi', () => {
  for (const lang of ['en', 'vi']) {
    assert.equal(json(`../../i18n/locales/${lang}/streamLog.json`).quotes.notLoaded, undefined, `${lang} streamLog.quotes.notLoaded`)
  }
  assert.doesNotMatch(read('../../components/sessions/useQuoteSources.ts'), /notLoaded/)
})
