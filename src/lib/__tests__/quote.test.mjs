// Unit tests for lib/quote.ts (Quote → the session's composer draft).
// Run: node --test src/lib/__tests__/quote.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  QUOTE_EXCERPT_MAX_CHARS, appendQuote, composeWithQuotes, draftWithQuote, draftFromSentPrompt, draftQuoteLink, draftQuoteOf, entryOrTextQuote, fileQuote,
  pendingRunQuotes, pickQuoteRun, promptQuote, quoteInput, quoteSetViews, quoteSourceLabel, sanitizeDraftQuotes,
  sentBubbleView, serializeQuotes, stripQuotePrefix,
} from '../quote.ts'

test('appendQuote: into an empty draft, leaving a blank line to type below', () => {
  assert.equal(appendQuote('', 'hello'), '> hello\n\n')
})

test('appendQuote: every line is quoted, blank lines stay inside the quote', () => {
  assert.equal(appendQuote('', 'a\n\nb'), '> a\n>\n> b\n\n')
})

test('appendQuote: after typed text, separated by a blank line', () => {
  assert.equal(appendQuote('please check', 'x = 1'), 'please check\n\n> x = 1\n\n')
})

test('appendQuote: trailing whitespace of the draft collapses to one blank line', () => {
  assert.equal(appendQuote('note  \n\n\n', 'q'), 'note\n\n> q\n\n')
})

test('appendQuote: quoting twice gives two blocks one blank line apart', () => {
  const once = appendQuote('', 'first')
  assert.equal(appendQuote(once, 'second'), '> first\n\n> second\n\n')
})

test('appendQuote: text typed after a quote stays, the next quote goes below it', () => {
  assert.equal(appendQuote('> first\n\nwhy?', 'second'), '> first\n\nwhy?\n\n> second\n\n')
})

test('appendQuote: a blank quote leaves the draft untouched', () => {
  assert.equal(appendQuote('draft', ''), 'draft')
  assert.equal(appendQuote('draft', ' \n\t\n'), 'draft')
})

test('appendQuote: CRLF and surrounding blank lines are dropped, indentation kept', () => {
  assert.equal(appendQuote('', '\r\n\r\n  if (x) {\r\n    y()\r\n  }\r\n\r\n'), '>   if (x) {\n>     y()\n>   }\n\n')
})

test('appendQuote: a source is the first quoted line', () => {
  assert.equal(appendQuote('', 'const a = 1', { path: 'src/a.ts' }), '> `src/a.ts`\n> const a = 1\n\n')
})

test('appendQuote: a source line range, a single line shown once', () => {
  assert.equal(
    appendQuote('', 'x', { path: 'a.ts', lines: { start: 12, end: 20 } }),
    '> `a.ts:12-20`\n> x\n\n',
  )
  assert.equal(appendQuote('', 'x', { path: 'a.ts', lines: { start: 7, end: 7 } }), '> `a.ts:7`\n> x\n\n')
})

// ── pickQuoteRun: where a quote from a file window goes ─────────────────────
const at = (r) => r.at
const runs = [
  { id: 'old', at: '2026-11-01T00:00:00Z' },
  { id: 'new', at: '2026-11-07T00:00:00Z' },
  { id: 'worker', at: '2026-11-08T00:00:00Z', conductor_run_id: 'new' },
  { id: 'mid', at: '2026-11-05T00:00:00Z' },
]

test('pickQuoteRun: the run that opened the file wins, even an older one', () => {
  assert.equal(pickQuoteRun(runs, 'old', at)?.id, 'old')
})

test('pickQuoteRun: the opener may be a worker', () => {
  assert.equal(pickQuoteRun(runs, 'worker', at)?.id, 'worker')
})

test('pickQuoteRun: no opener → the latest session, workers skipped', () => {
  assert.equal(pickQuoteRun(runs, null, at)?.id, 'new')
  assert.equal(pickQuoteRun(runs, undefined, at)?.id, 'new')
})

test('pickQuoteRun: an opener that is gone → the latest session', () => {
  assert.equal(pickQuoteRun(runs, 'deleted', at)?.id, 'new')
})

test('pickQuoteRun: a project without sessions → none (Quote hidden)', () => {
  assert.equal(pickQuoteRun([], null, at), null)
  assert.equal(pickQuoteRun([], 'x', at), null)
  assert.equal(pickQuoteRun([{ id: 'w', at: 'x', conductor_run_id: 'c' }], null, at), null)
})

// ── Structured quotes (UX-29) ───────────────────────────────────────────────
const anchor = { entryId: 'msg_1', block: 0, start: 4, end: 7 }
const entryQ = entryOrTextQuote('q1', 'cat', 'r1', anchor)
const fileQ = fileQuote('q2', 'let a = 1', { path: 'src/a.ts', lines: { start: 3, end: 5 } })
const textQ = entryOrTextQuote('q3', 'my own question', 'r1', null)

test('entryOrTextQuote: anchored to a message, or plain text without an anchor', () => {
  assert.deepEqual(entryQ, {
    id: 'q1', kind: 'entry', excerpt: 'cat', run_id: 'r1', source_entry_id: 'msg_1', block_index: 0, start: 4, end: 7,
  })
  assert.deepEqual(textQ, { id: 'q3', kind: 'text', excerpt: 'my own question' })
})

test('a note typed in the Quote popover (UX-46) goes on the new quote; a blank one does not', () => {
  assert.equal(entryOrTextQuote('q', 'cat', 'r1', anchor, 'why?\nreally').note, 'why?\nreally')
  assert.equal(entryOrTextQuote('q', 'cat', 'r1', null, 'why?').note, 'why?')
  assert.equal(fileQuote('q', 'x', { path: 'a.ts' }, 'look here').note, 'look here')
  for (const note of [undefined, '', '  \n ']) {
    assert.ok(!('note' in entryOrTextQuote('q', 'cat', 'r1', anchor, note)), JSON.stringify(note))
    assert.ok(!('note' in entryOrTextQuote('q', 'cat', null, null, note)), JSON.stringify(note))
    assert.ok(!('note' in fileQuote('q', 'x', { path: 'a.ts' }, note)), JSON.stringify(note))
  }
})

test('wire format unchanged: the prompt is what quoting into the draft used to give', () => {
  // Before UX-29 each Quote ran appendQuote on the draft, then the user typed below.
  let old = appendQuote('', 'cat')
  old = appendQuote(old, 'let a = 1', { path: 'src/a.ts', lines: { start: 3, end: 5 } })
  old = appendQuote(old, 'my own question')
  const before = `${old}why is this?`
  assert.equal(composeWithQuotes([entryQ, fileQ, textQ], 'why is this?'), before)
  assert.equal(before, '> cat\n\n> `src/a.ts:3-5`\n> let a = 1\n\n> my own question\n\nwhy is this?')
  // Only quotes: the trailing blank lines go, as the send trims.
  assert.equal(composeWithQuotes([entryQ], ''), '> cat')
  // No quotes: the text as typed.
  assert.equal(composeWithQuotes([], 'hello'), 'hello')
})

test('a note goes right below its quote', () => {
  const noted = { ...entryQ, note: '  this one  ' }
  assert.equal(composeWithQuotes([noted, fileQ], 'ok'), '> cat\n\nthis one\n\n> `src/a.ts:3-5`\n> let a = 1\n\nok')
})

test('stripQuotePrefix: the bubble keeps what was typed after the quotes', () => {
  const prefix = serializeQuotes([entryQ, fileQ])
  assert.equal(stripQuotePrefix(composeWithQuotes([entryQ, fileQ], 'why?'), prefix), 'why?')
  assert.equal(stripQuotePrefix(composeWithQuotes([entryQ, fileQ], ''), prefix), '')
  assert.equal(stripQuotePrefix('something else', prefix), null)
  assert.equal(stripQuotePrefix('plain', ''), 'plain')
})

test('quoteInput: what the send saves for each kind', () => {
  assert.deepEqual(quoteInput({ ...entryQ, note: ' n ' }), {
    kind: 'entry', source_run_id: 'r1', source_entry_id: 'msg_1', block_index: 0, start_offset: 4, end_offset: 7,
    excerpt: 'cat', note: 'n',
  })
  assert.deepEqual(quoteInput(fileQ), { kind: 'file', path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1', note: '' })
  assert.deepEqual(quoteInput(textQ), { kind: 'text', excerpt: 'my own question', note: '' })
})

const row = (over) => ({
  id: 'x', run_id: 'r1', quote_set: 's1', position: 0, kind: 'entry', source_run_id: 'r1', source_entry_id: 'msg_1',
  block_index: 0, start_offset: 4, end_offset: 7, path: null, line_start: null, line_end: null, excerpt: 'cat', note: '',
  created_at: 'c', source_offset: 120, ...over,
})

test('quoteSetViews: cards per prompt in order; a gone source is not clickable', () => {
  const views = quoteSetViews([
    row({ id: 'b', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1', source_offset: null }),
    row({ id: 'a', position: 0 }),
    row({ id: 'c', quote_set: 's2', source_offset: null }),
    row({ id: 'd', quote_set: 's2', position: 1, source_offset: null, pending: true }),
  ])
  const s1 = views.get('s1')
  assert.deepEqual(s1.cards.map((c) => [c.quote.id, c.jumpable]), [['a', true], ['b', true]])
  assert.equal(s1.prefix, serializeQuotes([entryQ, fileQ]))
  assert.deepEqual(views.get('s2').cards.map((c) => [c.quote.id, c.jumpable]), [['c', false], ['d', true]])
})

test('sentBubbleView: cards and the typed text, or the text alone when the quotes do not open it', () => {
  assert.deepEqual(sentBubbleView('hello', null), { cards: [], text: 'hello' })
  const note = 'n'.repeat(3_400)
  const sent = composeWithQuotes([{ ...entryQ, note }, fileQ], 'why?')
  const rows = [
    row({ id: 'e', note }),
    row({ id: 'f', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1' }),
  ]
  const whole = quoteSetViews(rows).get('s1')
  assert.deepEqual(sentBubbleView(sent, whole), { cards: whole.cards, text: 'why?' })
  // A text that doesn't hold the quotes (a log rebuilt from a transcript): no cards, the text as is.
  assert.deepEqual(sentBubbleView('edited elsewhere', whole), { cards: [], text: 'edited elsewhere' })
})

test('sentBubbleView: a note cut at the old cap is read back whole from the text', () => {
  const json = (k) => `{\n  "path": "${k}",\n\n  "users": [${'"x", '.repeat(800)}"y"]\n}`
  const notes = [json('a'), json('b')]
  const quotes = [{ ...entryQ, note: notes[0] }, { ...fileQ, note: notes[1] }]
  const rows = [
    row({ id: 'e', note: notes[0].slice(0, 2_000) }),
    row({ id: 'f', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1', note: notes[1].slice(0, 2_000) }),
  ]
  const cut = quoteSetViews(rows).get('s1')
  const typed = sentBubbleView(composeWithQuotes(quotes, 'why?'), cut)
  assert.deepEqual(typed.cards.map((c) => c.quote.note), [notes[0], notes[1]])
  assert.deepEqual(typed.cards.map((c) => [c.quote.id, c.jumpable]), [['e', true], ['f', true]])
  assert.equal(typed.text, 'why?')
  // The last note cut and nothing typed after it: the rest of the text is that note.
  assert.deepEqual(sentBubbleView(composeWithQuotes(quotes, ''), cut).cards.map((c) => c.quote.note), notes)
  assert.equal(sentBubbleView(composeWithQuotes(quotes, ''), cut).text, '')
})

test('sentBubbleView: a cut note that the text does not continue gives the text alone', () => {
  const note = 'n'.repeat(3_000)
  const rows = [row({ id: 'e', note: 'm'.repeat(2_000) })]
  const sent = composeWithQuotes([{ ...entryQ, note }], 'why?')
  assert.deepEqual(sentBubbleView(sent, quoteSetViews(rows).get('s1')), { cards: [], text: sent })
})

test('sentBubbleView: a quote without a note between cut ones keeps an empty note', () => {
  const long = 'z'.repeat(2_500)
  const quotes = [{ ...entryQ, note: long }, fileQ, { ...textQ, note: long }]
  const rows = [
    row({ id: 'e', note: long.slice(0, 2_000) }),
    row({ id: 'f', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1' }),
    row({ id: 't', position: 2, kind: 'text', source_entry_id: null, excerpt: 'my own question', note: long.slice(0, 2_000) }),
  ]
  const view = sentBubbleView(composeWithQuotes(quotes, 'and?'), quoteSetViews(rows).get('s1'))
  assert.deepEqual(view.cards.map((c) => c.quote.note), [long, '', long])
  assert.equal(view.text, 'and?')
})

test('sentBubbleView: a last note kept whole leaves every typed paragraph to the text', () => {
  const long = 'z'.repeat(2_500)
  const quotes = [{ ...entryQ, note: long }, { ...fileQ, note: 'short' }]
  const rows = [
    row({ id: 'e', note: long.slice(0, 2_000) }),
    row({ id: 'f', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1', note: 'short' }),
  ]
  const view = sentBubbleView(composeWithQuotes(quotes, 'one\n\ntwo'), quoteSetViews(rows).get('s1'))
  assert.deepEqual(view.cards.map((c) => c.quote.note), [long, 'short'])
  assert.equal(view.text, 'one\n\ntwo')
})

test('pendingRunQuotes: cards for a prompt just sent, entry sources counted as there', () => {
  const rows = pendingRunQuotes('r1', 's9', [entryQ, fileQ])
  assert.deepEqual(rows.map((r) => [r.quote_set, r.position, r.kind, r.pending]), [['s9', 0, 'entry', true], ['s9', 1, 'file', false]])
  const view = quoteSetViews(rows).get('s9')
  assert.deepEqual(view.cards.map((c) => c.jumpable), [true, true])
})

test('draftFromSentPrompt (for UX-30): typed text and quote cards back, ids fresh', () => {
  let n = 0
  const newId = () => `new-${++n}`
  const sent = composeWithQuotes([{ ...entryQ, note: 'see' }, fileQ], 'why?')
  const rows = [
    row({ id: 'f', position: 1, kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 3, line_end: 5, excerpt: 'let a = 1' }),
    row({ id: 'e', position: 0, note: 'see' }),
  ]
  const draft = draftFromSentPrompt(sent, rows, newId)
  assert.equal(draft.text, 'why?')
  assert.deepEqual(draft.quotes, [
    { id: 'new-1', kind: 'entry', excerpt: 'cat', note: 'see', run_id: 'r1', source_entry_id: 'msg_1', block_index: 0, start: 4, end: 7 },
    { id: 'new-2', kind: 'file', excerpt: 'let a = 1', path: 'src/a.ts', lines: { start: 3, end: 5 } },
  ])
  // Sending the rebuilt draft gives the same prompt again.
  assert.equal(composeWithQuotes(draft.quotes, draft.text), sent)
  // A text that no longer starts with its quotes keeps them inside, nothing doubled.
  assert.deepEqual(draftFromSentPrompt('edited elsewhere', rows, newId), { text: 'edited elsewhere', quotes: [] })
})

test('sanitizeDraftQuotes: stored quotes survive a reload, malformed ones are dropped', () => {
  const stored = JSON.parse(JSON.stringify([{ ...entryQ, note: 'n' }, fileQ, textQ]))
  assert.deepEqual(sanitizeDraftQuotes(stored), [{ ...entryQ, note: 'n' }, fileQ, textQ])
  assert.deepEqual(sanitizeDraftQuotes([
    { id: 'a', kind: 'entry', excerpt: 'x', run_id: 'r', source_entry_id: 'm', block_index: 0, start: 5, end: 2 },
    { id: 'b', kind: 'file', excerpt: 'x' },
    { id: '', kind: 'text', excerpt: 'x' },
    { id: 'c', kind: 'text', excerpt: '  ' },
    { id: 'd', kind: 'other', excerpt: 'x' },
    null,
  ]), [])
  assert.deepEqual(sanitizeDraftQuotes('nope'), [])
})

// ── Quotes of the user's own prompts (UX-145) ──────────────────────────────
const promptQ = promptQuote('p1', 'tôi thấy', 'r1', 2048, { start: 0, end: 8 }, '  why  ')

test('promptQuote: anchored by its record offset, saved and read back as such', () => {
  assert.deepEqual(promptQ, {
    id: 'p1', kind: 'prompt', excerpt: 'tôi thấy', run_id: 'r1', prompt_offset: 2048, start: 0, end: 8, note: '  why  ',
  })
  assert.deepEqual(quoteInput(promptQ), {
    kind: 'prompt', source_run_id: 'r1', prompt_offset: 2048, start_offset: 0, end_offset: 8, excerpt: 'tôi thấy', note: 'why',
  })
  const [sent] = pendingRunQuotes('r1', 's1', [promptQ])
  assert.deepEqual(draftQuoteOf(sent, 'again'), { ...promptQ, id: 'again', note: 'why' })
  // The blockquote the model gets is the same as for any quote.
  assert.equal(serializeQuotes([promptQ]), serializeQuotes([{ ...textQ, excerpt: 'tôi thấy', note: 'why' }]))
})

test('a prompt quote leads back while its record is in the log; a gone one is not clickable', () => {
  const views = quoteSetViews([
    row({ id: 'a', kind: 'prompt', source_entry_id: null, block_index: null, prompt_offset: 2048, source_offset: 2048 }),
    row({ id: 'b', position: 1, kind: 'prompt', source_entry_id: null, block_index: null, prompt_offset: 4096, source_offset: null }),
  ])
  assert.deepEqual(views.get('s1').cards.map((c) => [c.quote.id, c.jumpable]), [['a', true], ['b', false]])
  // Just sent: the quoted prompt's record is in the log already.
  const [sent] = pendingRunQuotes('r1', 's9', [promptQ])
  assert.deepEqual([sent.source_offset, sent.pending], [2048, false])
  assert.equal(quoteSetViews([sent]).get('s9').cards[0].jumpable, true)
  assert.deepEqual(draftQuoteLink(promptQ, () => false, false), { to: 'message', quote: pendingRunQuotes('r1', '', [promptQ])[0] })
})

test('sanitizeDraftQuotes: a prompt quote survives a reload, a broken one is dropped', () => {
  const stored = JSON.parse(JSON.stringify([promptQ]))
  assert.deepEqual(sanitizeDraftQuotes(stored), [promptQ])
  assert.deepEqual(sanitizeDraftQuotes([
    { ...promptQ, prompt_offset: -1 },
    { ...promptQ, start: 4, end: 4 },
    { ...promptQ, run_id: '' },
  ]), [])
})

// ── Diff quotes: the old side (TU-02) ───────────────────────────────────────

const oldQ = fileQuote('q9', '-gone\n-also', { path: 'src/a.ts', lines: { start: 12, end: 14 }, side: 'old' })

test('quoteSourceLabel: the old side reads "(before)"; no side is unchanged', () => {
  assert.equal(quoteSourceLabel({ path: 'a.ts', lines: { start: 12, end: 14 }, side: 'old' }), 'a.ts:12-14 (before)')
  assert.equal(quoteSourceLabel({ path: 'a.ts', lines: { start: 3, end: 3 }, side: 'old' }), 'a.ts:3 (before)')
  assert.equal(quoteSourceLabel({ path: 'a.ts', side: 'old' }), 'a.ts (before)')
  assert.equal(quoteSourceLabel({ path: 'a.ts', lines: { start: 3, end: 5 } }), 'a.ts:3-5')
})

test('serializeQuotes: an old-side quote carries "(before)" in its source line', () => {
  assert.equal(serializeQuotes([oldQ]), '> `src/a.ts:12-14 (before)`\n> -gone\n> -also\n\n')
  assert.equal(serializeQuotes([fileQ]), '> `src/a.ts:3-5`\n> let a = 1\n\n')
})

test('composeWithQuotes: two diff quotes on two files go out in order', () => {
  const b = fileQuote('q8', '+x', { path: 'src/b.ts', lines: { start: 1, end: 1 } }, 'why?')
  assert.equal(composeWithQuotes([oldQ, b], 'ok'),
    '> `src/a.ts:12-14 (before)`\n> -gone\n> -also\n\n> `src/b.ts:1`\n> +x\n\nwhy?\n\nok')
})

test('quoteInput → draftQuoteOf keeps the old side', () => {
  const input = quoteInput(oldQ)
  assert.equal(input.side, 'old')
  assert.equal(quoteInput(fileQ).side, undefined)
  const sent = pendingRunQuotes('r1', 's1', [oldQ])[0]
  assert.equal(sent.side, 'old')
  assert.deepEqual(draftQuoteOf(sent, 'n1'), { ...oldQ, id: 'n1' })
})

test('quoteSetViews + sentBubbleView: an old-side quote keeps its card', () => {
  const rows = [row({ id: 'o', kind: 'file', source_entry_id: null, path: 'src/a.ts', line_start: 12, line_end: 14, excerpt: '-gone\n-also', side: 'old' })]
  const set = quoteSetViews(rows).get('s1')
  const view = sentBubbleView(`${serializeQuotes([oldQ])}please`, set)
  assert.equal(view.cards.length, 1)
  assert.equal(view.text, 'please')
})

test('sanitizeDraftQuotes: keeps side "old", drops anything else', () => {
  const [a, b] = sanitizeDraftQuotes([
    { id: 'a', kind: 'file', excerpt: '-x', path: 'p', side: 'old' },
    { id: 'b', kind: 'file', excerpt: '+x', path: 'p', side: 'bogus' },
  ])
  assert.equal(a.side, 'old')
  assert.equal('side' in b, false)
})

test('sanitizeDraftQuotes: a card brought back from the side chat keeps its origin after a reload', () => {
  const stored = JSON.parse(JSON.stringify([
    { ...entryQ, origin: 'side_chat' },
    { ...textQ, origin: 'side_chat' },
    { ...entryQ, id: 'q9', origin: 'bogus' },
  ]))
  const [a, b, c] = sanitizeDraftQuotes(stored)
  assert.deepEqual(a, { ...entryQ, origin: 'side_chat' })
  assert.deepEqual(b, { ...textQ, origin: 'side_chat' })
  assert.equal('origin' in c, false)
})

test('draftQuoteLink: an old-side quote opens the file at the top', () => {
  assert.deepEqual(draftQuoteLink(oldQ, () => false, false), { to: 'file', path: 'src/a.ts', line: null })
})

test('QUOTE_EXCERPT_MAX_CHARS mirrors the backend clip (EXCERPT_MAX_CHARS in runs/quotes.rs)', () => {
  assert.equal(QUOTE_EXCERPT_MAX_CHARS, 20000)
})

// ── draftWithQuote (a side chat tab's draft from "Ask on the side", SE-14) ─────

test('draftWithQuote: an empty draft gets the one card, no text typed for the user', () => {
  const q = entryOrTextQuote('q1', 'the answer', 'main-1', { entryId: 'msg_01', block: 0, start: 4, end: 14 })
  const d = draftWithQuote({}, q)
  assert.deepEqual(d.quotes, [q])
  assert.equal(d.text ?? '', '')
})

test('draftWithQuote: what the draft had stays, the card goes last', () => {
  const old = entryOrTextQuote('q0', 'before', null, null)
  const q = entryOrTextQuote('q1', 'x', null, null)
  const draft = { text: 'typed', images: [{ name: 'a.png' }], quotes: [old] }
  const d = draftWithQuote(draft, q)
  assert.deepEqual(d, { text: 'typed', images: [{ name: 'a.png' }], quotes: [old, q] })
  assert.deepEqual(draft.quotes, [old], 'the stored draft is not changed in place')
})

test('draftWithQuote: a blank excerpt leaves the draft as it was', () => {
  const draft = { text: 't' }
  assert.equal(draftWithQuote(draft, entryOrTextQuote('q1', '  \n', null, null)), draft)
})

test('draftWithQuote: the card keeps the main session as its source, Claude and Codex logs alike', () => {
  // Claude: an assistant message id from the SDK; Codex: an item id. Both anchor the same way.
  for (const entryId of ['msg_01AbCd', 'item_7']) {
    const q = entryOrTextQuote('q1', 'sel', 'main-1', { entryId, block: 1, start: 2, end: 5 })
    const [card] = draftWithQuote({}, q).quotes
    assert.deepEqual(card, { id: 'q1', kind: 'entry', excerpt: 'sel', run_id: 'main-1', source_entry_id: entryId, block_index: 1, start: 2, end: 5 })
  }
  const prompt = promptQuote('q2', 'asked', 'main-1', 4096, { start: 0, end: 5 })
  assert.deepEqual(draftWithQuote({}, prompt).quotes, [prompt])
  // No anchor (a question bubble, a message without an id): a plain text card, no note asked for.
  assert.deepEqual(draftWithQuote({}, entryOrTextQuote('q3', 'plain', 'main-1', null)).quotes, [{ id: 'q3', kind: 'text', excerpt: 'plain' }])
})
