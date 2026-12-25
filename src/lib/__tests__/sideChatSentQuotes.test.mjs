// Quote cards on the side chat's sent messages: where each card leads
// (sideChatSentQuoteLink, the SE-51 rule read from the stored row), the sets
// the panel's log gets (sideChatQuoteSets), the per-run read that ignores a
// late answer (latestQuoteRows), and source-level checks of the wiring.
// Run: node --test src/lib/__tests__/sideChatSentQuotes.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { composeWithQuotes, draftQuoteOf, quoteSetViews, sentBubbleView } from '../quote.ts'
import { latestQuoteRows, memoSideChatQuoteSets, sideChatQuoteSets, sideChatQuoteSignature, sideChatSentQuoteLink } from '../sideChatSentQuotes.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

const row = (over) => ({
  id: 'r', run_id: 'side-1', quote_set: 's1', position: 0, kind: 'text', source_run_id: null, source_entry_id: null,
  block_index: null, start_offset: null, end_offset: null, path: null, line_start: null, line_end: null, side: null,
  prompt_offset: null, excerpt: 'quoted', note: '', created_at: '', source_offset: null, ...over,
})
// The side chat's own answer, still in its log (offset found).
const ownEntry = row({ id: 'r1', kind: 'entry', source_run_id: 'side-1', source_entry_id: 'm9', block_index: 1, start_offset: 3, end_offset: 9, source_offset: 500 })
// Asked on the side from the main session; the offset was resolved in the side log copy.
const mainEntry = row({ id: 'r2', kind: 'entry', source_run_id: 'main-1', source_entry_id: 'm2', block_index: 0, start_offset: 0, end_offset: 4, source_offset: 77 })
const mainPrompt = row({ id: 'r3', kind: 'prompt', source_run_id: 'main-1', prompt_offset: 120, start_offset: 0, end_offset: 5, source_offset: null })
const file = row({ id: 'r4', kind: 'file', path: 'src/main.rs', line_start: 4, line_end: 6 })
const text = row({ id: 'r5', kind: 'text' })

const docked = {
  sideRunId: 'side-1', mainRunId: 'main-1', inWindow: false,
  onScreen: (id) => id === 'm2', moreLoadable: false, sideHasMessage: (id) => id === 'm8',
}
const win = { ...docked, inWindow: true }

test('the sets keep the rows\' order and prefix, so the bubble drops the blockquote', () => {
  const rows = [{ ...text, id: 'b', position: 1, excerpt: 'second' }, { ...file, id: 'a', position: 0 }]
  const { sets } = sideChatQuoteSets(rows, docked)
  const set = sets.get('s1')
  assert.deepEqual(set.cards.map((c) => c.quote.id), ['a', 'b'])
  const sent = composeWithQuotes([...rows].sort((x, y) => x.position - y.position).map((q) => draftQuoteOf(q, q.id)), 'typed')
  const view = sentBubbleView(sent, set)
  assert.equal(view.text, 'typed')
  assert.deepEqual(view.cards.map((c) => c.quote.id), ['a', 'b'])
})

test('a text without the quotes, or no stored set, keeps the bubble text as it is', () => {
  const { sets } = sideChatQuoteSets([file], docked)
  assert.deepEqual(sentBubbleView('plain text', sets.get('s1')), { cards: [], text: 'plain text' })
  assert.deepEqual(sentBubbleView('> quoted\n\ntyped', sets.get('missing')), { cards: [], text: '> quoted\n\ntyped' })
})

test('an own answer leads to the side chat\'s log with the row\'s anchor, docked and in the window', () => {
  for (const ctx of [docked, win]) {
    for (const q of [ownEntry, { ...ownEntry, source_offset: null, source_entry_id: 'm8' }]) {
      const link = sideChatSentQuoteLink(q, ctx)
      assert.equal(link.to, 'sideChat')
      assert.equal(link.sideRunId, 'side-1')
      assert.equal(link.quote.source_entry_id, q.source_entry_id)
      assert.equal(link.quote.block_index, 1)
      assert.equal(link.quote.start_offset, 3)
      assert.equal(link.quote.end_offset, 9)
    }
    const card = sideChatQuoteSets([ownEntry], ctx).sets.get('s1').cards[0]
    assert.equal(card.jumpable, true)
  }
})

test('a null source run counts as the side run\'s own', () => {
  assert.equal(sideChatSentQuoteLink({ ...ownEntry, source_run_id: null }, docked).to, 'sideChat')
})

test('an own answer no longer in the side log is gone', () => {
  const gone = { ...ownEntry, source_offset: null }
  assert.deepEqual(sideChatSentQuoteLink(gone, docked), { to: 'none', reason: 'gone' })
  const card = sideChatQuoteSets([gone], docked).sets.get('s1').cards[0]
  assert.equal(card.jumpable, false)
  assert.equal('linkless' in card, false)
})

test('a main answer leads to the main log by lookup, never by the side log\'s offset', () => {
  for (const q of [mainEntry, { ...mainEntry, source_entry_id: 'old' }]) {
    const ctx = q.source_entry_id === 'old' ? { ...docked, moreLoadable: true } : docked
    const link = sideChatSentQuoteLink(q, ctx)
    assert.equal(link.to, 'message')
    assert.equal(link.quote.source_offset, null)
    assert.equal(link.quote.pending, true)
    assert.equal(link.quote.run_id, 'main-1')
    assert.equal(link.quote.source_entry_id, q.source_entry_id)
  }
  assert.equal(sideChatQuoteSets([mainEntry], docked).sets.get('s1').cards[0].jumpable, true)
})

test('a main answer not on screen with nothing more to load is gone', () => {
  const q = { ...mainEntry, source_entry_id: 'old' }
  assert.deepEqual(sideChatSentQuoteLink(q, docked), { to: 'none', reason: 'gone' })
  assert.equal(sideChatQuoteSets([q], docked).sets.get('s1').cards[0].jumpable, false)
})

test('a main prompt leads to the main log, even without an offset read from the side log', () => {
  const link = sideChatSentQuoteLink(mainPrompt, docked)
  assert.equal(link.to, 'message')
  assert.equal(link.quote.prompt_offset, 120)
  assert.equal(link.quote.run_id, 'main-1')
  assert.equal(sideChatQuoteSets([mainPrompt], docked).sets.get('s1').cards[0].jumpable, true)
})

test('a file card opens its file at its line, an old-side one at the top', () => {
  assert.deepEqual(sideChatSentQuoteLink(file, docked), { to: 'file', path: 'src/main.rs', line: 4 })
  assert.deepEqual(sideChatSentQuoteLink({ ...file, side: 'old' }, docked), { to: 'file', path: 'src/main.rs', line: null })
  assert.equal(sideChatQuoteSets([file], docked).sets.get('s1').cards[0].jumpable, true)
})

test('no link by rule: no jump and not shown as gone', () => {
  const ownPrompt = { ...mainPrompt, source_run_id: 'side-1', source_offset: 40 }
  const cases = [[ownPrompt, docked], [text, docked], [mainEntry, win], [mainPrompt, win], [file, win]]
  for (const [q, ctx] of cases) {
    assert.deepEqual(sideChatSentQuoteLink(q, ctx), { to: 'none', reason: null })
    const card = sideChatQuoteSets([q], ctx).sets.get('s1').cards[0]
    assert.equal(card.jumpable, false)
    assert.equal(card.linkless, true)
  }
})

test('a quote of another run is gone, also in the window', () => {
  for (const ctx of [docked, win]) {
    for (const q of [{ ...mainEntry, source_run_id: 'other-9' }, { ...mainPrompt, source_run_id: 'other-9' }]) {
      assert.deepEqual(sideChatSentQuoteLink(q, ctx), { to: 'none', reason: 'gone' })
    }
  }
})

test('the links are keyed by row id and hold no engine input', () => {
  const { links } = sideChatQuoteSets([ownEntry, mainEntry, file], docked)
  assert.deepEqual([...links.keys()], ['r1', 'r2', 'r4'])
  assert.equal(links.get('r2').to, 'message')
  // Same rows and context for a Claude or a Codex side chat: the rule never reads an engine.
  assert.equal(read('../sideChatSentQuotes.ts').includes('engine'), false)
})

test('the main log\'s cards are unchanged: no linkless flag, jumpable from the backend', () => {
  const cards = quoteSetViews([ownEntry, mainPrompt, text]).get('s1').cards
  for (const c of cards) assert.equal('linkless' in c, false)
  assert.deepEqual(cards.map((c) => c.jumpable), [true, false, false])
})

test('the signature changes only when a card\'s state does', () => {
  const rows = [ownEntry, mainEntry, file]
  const sig = sideChatQuoteSignature(rows, docked)
  assert.equal(sideChatQuoteSignature(rows, { ...docked, onScreen: (id) => id === 'm2' }), sig)
  assert.equal(sideChatQuoteSignature(rows, { ...docked, sideHasMessage: () => false }), sig)
  assert.notEqual(sideChatQuoteSignature(rows, { ...docked, onScreen: () => false }), sig)
  assert.notEqual(sideChatQuoteSignature(rows, win), sig)
  assert.notEqual(sideChatQuoteSignature([ownEntry], docked), sig)
})

test('the memo keeps the same sets while no card changes, and builds new ones when one does', () => {
  const sets = memoSideChatQuoteSets()
  const rows = [ownEntry, mainEntry]
  const first = sets(rows, docked)
  // The main log streamed a delta: the rule read it again, no card changed.
  assert.equal(sets(rows, { ...docked, onScreen: (id) => id === 'm2' }), first)
  const gone = sets(rows, { ...docked, onScreen: () => false })
  assert.notEqual(gone, first)
  assert.equal(gone.sets.get('s1').cards[1].jumpable, false)
  assert.notEqual(sets([...rows], { ...docked, onScreen: () => false }), gone)
})

const deferred = () => {
  let resolve, reject
  const promise = new Promise((res, rej) => { resolve = res; reject = rej })
  return { promise, resolve, reject }
}

test('a late read for an older call or another run is ignored', async () => {
  const calls = {}
  let shown = 'A'
  const applied = []
  const load = latestQuoteRows((id) => {
    calls[id] = calls[id] ?? []
    const d = deferred()
    calls[id].push(d)
    return d.promise
  }, () => shown, (rows) => applied.push(rows))
  const first = load('A')
  const second = load('A')
  calls.A[1].resolve(['new'])
  await second
  calls.A[0].resolve(['old'])
  await first
  assert.deepEqual(applied, [['new']])
  const third = load('A')
  shown = 'B'
  calls.A[2].resolve(['for A'])
  await third
  assert.deepEqual(applied, [['new']])
})

test('a failed read leaves no rows, warns once and does not throw', async () => {
  const warned = []
  const applied = []
  const load = latestQuoteRows(() => Promise.reject(new Error('boom')), () => 'A', (rows) => applied.push(rows), (...a) => warned.push(a))
  await load('A')
  assert.deepEqual(applied, [[]])
  assert.equal(warned.length, 1)
})

test('a failed read for a tab left behind does not clear the tab shown now', async () => {
  let shown = 'A'
  const applied = []
  const d = deferred()
  const load = latestQuoteRows(() => d.promise, () => shown, (rows) => applied.push(rows), () => {})
  const pending = load('A')
  shown = 'B'
  d.reject(new Error('late'))
  await pending
  assert.deepEqual(applied, [])
})

test('no side run: nothing is read', async () => {
  let called = 0
  const load = latestQuoteRows(() => { called++; return Promise.resolve([]) }, () => null, () => {})
  await load(null)
  assert.equal(called, 0)
})

test('the card shows "gone" only for a missing source, and its button only when it leads somewhere', () => {
  const src = read('../../components/SentQuoteCard.vue')
  assert.match(src, /const gone = computed\(\(\) => [^\n]*!props\.card\.jumpable && !props\.card\.linkless\)/)
  assert.match(src, /v-if="card\.jumpable"/)
})

test('the side chat panel gives its log the sets and follows a card', () => {
  const src = read('../../components/sessions/SideChatPanel.vue')
  assert.match(src, /const \{ quoteSets, followSentQuote \} = useSideChatSentQuotes\(\)/)
  assert.match(src, /:quote-sets="quoteSets"/)
  assert.match(src, /@quote-jump="followSentQuote"/)
  assert.match(src, /@open-file="openFile"/)
})

test('the composable reads the side run\'s rows, resets on a switch and routes each link', () => {
  const src = read('../../components/sessions/useSideChatSentQuotes.ts')
  assert.match(src, /const quoteSetsOf = memoSideChatQuoteSets\(\)/)
  assert.match(src, /computed\(\(\) => quoteSetsOf\(rows\.value,/)
  assert.match(src, /runsStore\.listRunQuotes\(id\)/)
  assert.match(src, /watch\(runId, \(id\) => \{\s*rows\.value = \[\]/)
  assert.match(src, /useQuoteSetRefresh\(entries, quoteSets, runId, load\)/)
  assert.match(src, /link\?\.to === 'message'\) void session\.jumpToQuote\(link\.quote\)/)
  assert.match(src, /link\?\.to === 'sideChat'\) void jumpToSideChatQuote\(link\.sideRunId, link\.quote\)/)
})

test('no new string: the cards reuse the stream log\'s quote keys', () => {
  for (const f of ['../sideChatSentQuotes.ts', '../../components/sessions/useSideChatSentQuotes.ts']) {
    assert.equal(/\bt\(/.test(read(f)), false)
  }
  for (const lang of ['en', 'vi']) {
    const quotes = JSON.parse(read(`../../i18n/locales/${lang}/streamLog.json`)).quotes
    for (const k of ['goToSource', 'openFile', 'sourceGone']) assert.equal(typeof quotes[k], 'string')
  }
})
