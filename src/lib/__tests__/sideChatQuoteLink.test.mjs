// The quote cards above the side chat's composer (SE-51): where each kind
// leads (sideChatDraftQuoteLink), and source-level checks that the composer
// follows them and hides a jump button that leads nowhere, while the main
// composer keeps its disabled button.
// Run: node --test src/lib/__tests__/sideChatQuoteLink.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { sideChatDraftQuoteLink } from '../sideChatQuoteLink.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')

// A quote of the side chat's own answer: kind entry, its run id the side chat's, no origin.
const ownEntry = { id: 'q1', kind: 'entry', excerpt: 'answer', run_id: 'side-1', source_entry_id: 'm9', block_index: 1, start: 3, end: 9 }
// Asked on the side from the main session's log.
const mainEntry = { id: 'q2', kind: 'entry', excerpt: 'main answer', run_id: 'main-1', source_entry_id: 'm2', block_index: 0, start: 0, end: 0 }
const mainPrompt = { id: 'q3', kind: 'prompt', excerpt: 'asked', run_id: 'main-1', prompt_offset: 120, start: 0, end: 5 }
const file = { id: 'q4', kind: 'file', excerpt: 'fn main()', path: 'src/main.rs', lines: { start: 4, end: 6 } }
const text = { id: 'q5', kind: 'text', excerpt: 'a question' }

const main = { sideRunId: 'side-1', inWindow: false, onScreen: (id) => id === 'm2', moreLoadable: false }
const win = { ...main, inWindow: true }

test('the side chat\'s own answer leads to the side chat\'s log, with its anchor', () => {
  for (const ctx of [main, win]) {
    const link = sideChatDraftQuoteLink(ownEntry, ctx)
    assert.equal(link.to, 'sideChat')
    assert.equal(link.sideRunId, 'side-1')
    assert.equal(link.quote.source_entry_id, 'm9')
    assert.equal(link.quote.block_index, 1)
    assert.equal(link.quote.start_offset, 3)
    assert.equal(link.quote.end_offset, 9)
  }
})

test('a prompt of the side chat has no message id to flash: it leads nowhere', () => {
  assert.deepEqual(sideChatDraftQuoteLink({ ...mainPrompt, run_id: 'side-1' }, main), { to: 'none', reason: null })
})

test('no side chat yet (its fork is on the way): a quote is not taken for its own', () => {
  const link = sideChatDraftQuoteLink(ownEntry, { ...main, sideRunId: null })
  assert.deepEqual(link, { to: 'none', reason: 'gone' })
})

test('in the main window a quote of the main session leads to its log, as in the main composer', () => {
  const link = sideChatDraftQuoteLink(mainEntry, main)
  assert.equal(link.to, 'message')
  assert.equal(link.quote.source_entry_id, 'm2')
  assert.equal(sideChatDraftQuoteLink(mainPrompt, main).to, 'message')
  assert.deepEqual(sideChatDraftQuoteLink({ ...mainEntry, source_entry_id: 'old' }, main), { to: 'none', reason: 'gone' })
  assert.equal(sideChatDraftQuoteLink({ ...mainEntry, source_entry_id: 'old' }, { ...main, moreLoadable: true }).to, 'message')
})

test('in the side chat\'s own window the main log and file tabs are not there: no link, no reason', () => {
  assert.deepEqual(sideChatDraftQuoteLink(mainEntry, win), { to: 'none', reason: null })
  assert.deepEqual(sideChatDraftQuoteLink(mainPrompt, win), { to: 'none', reason: null })
  assert.deepEqual(sideChatDraftQuoteLink(file, win), { to: 'none', reason: null })
})

test('a file quote opens its file at the line in the main window; a text quote leads nowhere', () => {
  assert.deepEqual(sideChatDraftQuoteLink(file, main), { to: 'file', path: 'src/main.rs', line: 4 })
  assert.deepEqual(sideChatDraftQuoteLink(text, main), { to: 'none', reason: null })
})

// Anchored to whole lines, so a commented-out line does not count.
test('the side chat composer links its quotes and follows them; the old dead map is gone', () => {
  const composer = read('../../components/sessions/SideChatComposer.vue')
  assert.doesNotMatch(composer, /noLinks/)
  assert.match(composer, /^ +:links="quoteLinks"$/m)
  assert.match(composer, /^ +hide-dead-jump$/m)
  assert.match(composer, /^ +@follow="followQuote"$/m)
  assert.match(composer, /^ {2}else if \(link\.to === 'sideChat'\) void jumpToSideChatQuote\(link\.sideRunId, link\.quote\)$/m)
  assert.match(composer, /^ {2}else if \(link\.to === 'message'\) void jumpToQuote\(link\.quote\)$/m)
  assert.match(composer, /^ {2}if \(link\.to === 'file'\) openFile\(link\.path, link\.line\)$/m)
})

test('the quote block hides a jump that leads nowhere only when asked; the main composer keeps it disabled', () => {
  const block = read('../../components/sessions/ComposerQuoteBlock.vue')
  assert.match(block, /^ {2}hideDeadJump\?: boolean$/m)
  assert.match(block, /^ +<span v-if="!linkOf\(q\) && !hideDeadJump" class="inline-flex"/m)
  assert.match(block, /^ +v-else-if="linkOf\(q\)"$/m)
  assert.doesNotMatch(read('../../components/sessions/RunComposer.vue'), /hide-dead-jump/)
})
