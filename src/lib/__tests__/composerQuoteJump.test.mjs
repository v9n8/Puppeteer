// The jump button on the quotes above the composer: where each kind of quote
// leads (draftQuoteLink, side chat quotes included), plus source-level checks
// of the button and its wiring, in the style of reviewUiV3b.test.mjs.
// Run: node --test src/lib/__tests__/composerQuoteJump.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { draftQuoteLink } from '../quote.ts'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

const sideEntry = {
  id: 'q1', kind: 'entry', excerpt: 'answer', run_id: 'side-1', source_entry_id: 'm9', block_index: 1, start: 3, end: 9,
  origin: 'side_chat',
}
// The side chat's message is never in the main log.
const notShown = () => false

test('draftQuoteLink: a side chat quote whose tab is open leads to that side chat, with its anchor', () => {
  const link = draftQuoteLink(sideEntry, notShown, false, { status: 'listed', ids: new Set(['side-1', 'side-2']) })
  assert.equal(link.to, 'sideChat')
  assert.equal(link.sideRunId, 'side-1')
  assert.equal(link.quote.source_entry_id, 'm9')
  assert.equal(link.quote.block_index, 1)
  assert.equal(link.quote.start_offset, 3)
  assert.equal(link.quote.end_offset, 9)
  assert.equal(link.quote.excerpt, 'answer')
})

test('draftQuoteLink: a side chat quote whose tab is gone (tabs listed) leads nowhere: gone', () => {
  assert.deepEqual(
    draftQuoteLink(sideEntry, notShown, true, { status: 'listed', ids: new Set(['side-2']) }),
    { to: 'none', reason: 'gone' },
  )
})

test('draftQuoteLink: tabs not listed yet: the side chat link stays, the click lists them', () => {
  const link = draftQuoteLink(sideEntry, notShown, false, { status: 'unlisted' })
  assert.equal(link.to, 'sideChat')
  assert.equal(link.sideRunId, 'side-1')
})

test('draftQuoteLink: no side chat here (session window, or no side chat state passed): popout', () => {
  assert.deepEqual(draftQuoteLink(sideEntry, notShown, false, { status: 'popout' }), { to: 'none', reason: 'popout' })
  assert.deepEqual(draftQuoteLink(sideEntry, notShown, false), { to: 'none', reason: 'popout' })
})

test('draftQuoteLink: an unanchored side chat card and plain text lead nowhere, without a reason', () => {
  const card = { id: 'q2', kind: 'text', excerpt: 'digest', origin: 'side_chat' }
  assert.deepEqual(draftQuoteLink(card, notShown, false, { status: 'listed', ids: new Set(['side-1']) }), { to: 'none', reason: null })
  assert.deepEqual(draftQuoteLink({ id: 'q3', kind: 'text', excerpt: 'x' }, notShown, false), { to: 'none', reason: null })
})

test('draftQuoteLink: a main log quote off screen while more history loads leads to its message, located on the jump', () => {
  const entry = { id: 'q4', kind: 'entry', excerpt: 'x', run_id: 'r1', source_entry_id: 'm1', block_index: 2, start: 4, end: 9 }
  const listed = { status: 'listed', ids: new Set(['r1']) }
  const link = draftQuoteLink(entry, notShown, true, listed)
  assert.equal(link.to, 'message')
  assert.equal(link.quote.run_id, 'r1')
  assert.equal(link.quote.source_entry_id, 'm1')
  assert.equal(link.quote.block_index, 2)
  assert.equal(link.quote.start_offset, 4)
  assert.equal(link.quote.end_offset, 9)
  // No offset yet: the jump asks the log for it.
  assert.equal(link.quote.source_offset, null)
  assert.equal(link.quote.pending, true)
  // Nothing more to load: the whole log is on screen, so the message is gone.
  assert.deepEqual(draftQuoteLink(entry, notShown, false, listed), { to: 'none', reason: 'gone' })
  assert.equal(draftQuoteLink(entry, (id) => id === 'm1', false, listed).to, 'message')
  // A side chat quote does not use the main log's paging.
  assert.deepEqual(
    draftQuoteLink(sideEntry, notShown, true, { status: 'listed', ids: new Set(['side-2']) }),
    { to: 'none', reason: 'gone' },
  )
})

test('the jump locates a draft quote\'s message through the store, one jump at a time, outside useRunLog', () => {
  const sources = read('../../components/sessions/useQuoteSources.ts')
  assert.match(sources, /^ {8}const found = await locateQuoteSource\(q, runId!, /m)
  // The lock is per session: a scan left running elsewhere does not block this one.
  assert.match(sources, /^ {2}let locating: string \| null = null$/m)
  assert.match(sources, /^ {4}if \(lookUp && \(!runId \|\| locating === runId\)\) return$/m)
  assert.match(sources, /^ {4}if \(lookUp\) locating = runId$/m)
  assert.match(sources, /\} finally \{\n {6}if \(lookUp && locating === runId\) locating = null\n {4}\}/)
  // Went live during the load: stop without a toast.
  assert.match(sources, /^ {8}if \(!log\.isViewingHistory\.value\) return$/m)
  assert.match(read('../../stores/runs.ts'),
    /invoke<number \| null>\('locate_run_message', \{ runId: run_id, messageId: message_id \}\)/)
  assert.match(read('../../../src-tauri/src/handlers.rs'), /^ +runs::quotes::locate_run_message,$/m)
  assert.doesNotMatch(read('../../components/sessions/useRunLog.ts'), /locate_run_message|locateRunMessage/)
})

test('the quote rows get a jump button: hidden for plain text, disabled with the reason as tooltip', () => {
  const block = read('../../components/sessions/ComposerQuoteBlock.vue')
  assert.match(block, /LocateFixed/)
  assert.match(block, /v-if="q\.kind !== 'text'"/)
  assert.match(block, /aria-disabled="true"/)
  assert.match(block, /run\.sideChat\.errors\.popout/)
  assert.match(block, /streamLog\.quotes\.goToSource/)
  assert.match(block, /streamLog\.quotes\.openFile/)
  // The button follows the quote like its row does; sending does not lock it.
  assert.match(block, /<button\s+v-else-if="linkOf\(q\)"\s+type="button"\s+:class="btn"\s+:title="jumpLabel\(q\)"\s+:aria-label="jumpLabel\(q\)"\s+@click="follow\(q\)"/)
})

test('a side chat quote that leads nowhere says why beside its label: the disabled button\'s tooltip cannot be focused', () => {
  const block = read('../../components/sessions/ComposerQuoteBlock.vue')
  const label = block.match(/^ *<span v-else-if="q\.origin === 'side_chat'"[^\n]*\n[\s\S]*?^ {16}<\/span>$/m)?.[0] ?? ''
  assert.match(label, /^ *<span class="shrink-0">\{\{ t\('run\.sideChat\.title'\) \}\}<\/span>$/m)
  assert.match(label, /^ *<template v-if="missing\(q\)">$/m)
  assert.match(label, /^ *<span class="truncate italic">\{\{ reasonText\(missing\(q\)\) \}\}<\/span>$/m)
})

// Anchored to whole lines, so a commented-out line does not count.
test('the composer leads a side chat quote to the side chat, whose log opens folded steps for it', () => {
  const composer = read('../../components/sessions/RunComposer.vue')
  assert.match(composer, /^const sideChat = useSideChatIfProvided\(\)$/m)
  assert.match(composer, /^ {2}else if \(link\.to === 'sideChat'\) void sideChat\?\.jumpToSideChatQuote\(link\.sideRunId, link\.quote\)$/m)
  assert.match(read('../../components/sessions/SideChatPanel.vue'), /^ +:quote-reveal="quoteReveal"$/m)
  const jump = read('../../components/sessions/useSideChatQuoteJump.ts')
  // Selecting the tab never forks a new side chat: a tab not found changes nothing.
  assert.match(jump, /^ {4}if \(!revealSideChatTab\(st, sideRunId\)\) return sourceGone\(\)$/m)
  assert.doesNotMatch(jump, /\bshow\(/)
  assert.match(jump, /^ {4}const found = root && quoteSourceIn\(root, /m)
  const sideChat = read('../../components/sessions/useSideChat.ts')
  assert.match(sideChat, /^ {2}const quoteJump = useSideChatQuoteJump\(session, \{ state, side, panelHere, loadedOrToast, historyRead: \(\) => historyRead \}\)$/m)
  assert.match(sideChat, /^ {4}\.\.\.quoteJump,$/m)
})

test('the side chat log follows a streaming answer only from its bottom, so a jump keeps the flashed source in view', () => {
  const panel = read('../../components/sessions/SideChatPanel.vue')
  assert.match(panel, /^const \{ onLogScroll \} = useSideChatFollow\(logEl, \(\) => tab\.value\?\.key, \(\) => entries\.value, quoteReveal\)$/m)
  assert.match(panel, /^ +@scroll\.passive="onLogScroll"$/m)
  // The old unconditional follow is gone.
  assert.doesNotMatch(panel, /scrollTo\(\{ top: logEl\.value\.scrollHeight \}\)/)
})

test('the jump button only reuses copy that exists in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const log = json(`../../i18n/locales/${lang}/streamLog.json`)
    const run = json(`../../i18n/locales/${lang}/run.json`)
    for (const key of ['goToSource', 'openFile', 'sourceGone']) assert.ok(log.quotes[key], `${lang} streamLog.quotes.${key}`)
    assert.equal(run.quotes.sourceNotLoaded, undefined, `${lang} run.quotes.sourceNotLoaded`)
    assert.equal(run.quotes.notLoadedShort, undefined, `${lang} run.quotes.notLoadedShort`)
    assert.ok(run.sideChat.errors.popout, `${lang} run.sideChat.errors.popout`)
  }
})
