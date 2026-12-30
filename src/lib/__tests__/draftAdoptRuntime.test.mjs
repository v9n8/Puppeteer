// Runtime fixture for another window's draft reaching the composer that shows
// the same session (a pop-out docked back, one session open in two windows):
// the real composer and drafts store (createRunSession, real Pinia stores) get
// the `storage` event another window's write fires, and the composer shows the
// stored draft without a session switch, so its next edit keeps it. Reuses the
// RT-36 harness in ./codexContextRuntime/ (see codexContextRuntime.test.mjs):
// only the Tauri bridge, the router and the element tree are fixtures.
//
// Run: node --test src/lib/__tests__/draftAdoptRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { loadDesktop, mountDesktop, settle } = await import('./codexContextRuntime/desktop.mjs')
const { createBackend, codexRun } = await import('./codexContextRuntime/backend.mjs')

const T = { timeout: 120_000 }
const KEY = 'puppeteer.chatDrafts'
const RUN = 'run-da-1'

// The drafts store listens on `window`; another window's write reaches it as a
// `storage` event, which the fixture window never fires by itself.
const storageListeners = []
const addListener = window.addEventListener
window.addEventListener = (type, fn, ...rest) => {
  if (type === 'storage') storageListeners.push(fn)
  return addListener.call(window, type, fn, ...rest)
}

let vite, desktop, quoteAppend
before(async () => {
  vite = await startVite()
  desktop = await loadDesktop(vite)
  quoteAppend = await vite.load('src/lib/quoteAppend.ts')
}, T)
after(async () => {
  await vite?.close()
})

const quote = (id, excerpt) => ({ id, kind: 'text', excerpt })
const draft = (text, quotes = []) => ({ text, images: [], files: [], ...(quotes.length ? { quotes } : {}) })

async function mount() {
  localStorage.clear()
  const from = storageListeners.length
  const d = await mountDesktop(desktop, { backend: createBackend({ runs: [codexRun(RUN)] }), runId: RUN })
  // Every store of this mount that follows storage; each reads only its own key.
  const listeners = storageListeners.slice(from)
  /** Another window stores `drafts` (the whole map) and this window hears of it. */
  async function otherWindowStores(drafts) {
    localStorage.setItem(KEY, JSON.stringify(drafts))
    for (const fn of listeners) fn({ key: KEY })
    await settle()
  }
  return { d, otherWindowStores }
}
const stored = () => JSON.parse(localStorage.getItem(KEY) ?? '{}')
const shown = (s) => ({ text: s.followUpInput.value, quotes: s.draftQuotes.value.map((q) => q.excerpt) })
function noErrors(d) {
  assert.deepEqual(d.errors.map((e) => `${e.info}: ${e.err?.stack ?? e.err}`), [])
}

test('a draft another window stores shows in the composer on screen, and typing after it keeps the cards', T, async () => {
  const { d, otherWindowStores } = await mount()
  try {
    const s = d.session
    assert.deepEqual(shown(s), { text: '', quotes: [] })
    await otherWindowStores({ [RUN]: draft('from the pop-out', [quote('q1', 'first'), quote('q2', 'second')]) })
    assert.deepEqual(shown(s), { text: 'from the pop-out', quotes: ['first', 'second'] })

    s.followUpInput.value = 'from the pop-out, and more'
    await settle()
    s.draftsStore.flush()
    assert.deepEqual(stored()[RUN].text, 'from the pop-out, and more')
    assert.deepEqual(stored()[RUN].quotes.map((q) => q.excerpt), ['first', 'second'])
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('a draft cleared in another window empties the composer, so typing does not bring it back', T, async () => {
  const { d, otherWindowStores } = await mount()
  try {
    const s = d.session
    await otherWindowStores({ [RUN]: draft('to be sent there', [quote('q1', 'card')]) })
    assert.deepEqual(shown(s), { text: 'to be sent there', quotes: ['card'] })
    await otherWindowStores({})
    assert.deepEqual(shown(s), { text: '', quotes: [] })

    s.followUpInput.value = 'new'
    await settle()
    s.draftsStore.flush()
    assert.deepEqual(stored()[RUN], draft('new'))
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('a message being edited is not replaced; Cancel shows the draft another window stored meanwhile', T, async () => {
  const { d, otherWindowStores } = await mount()
  try {
    const s = d.session
    s.followUpInput.value = 'half-written'
    await settle()
    d.editResend().start(1, 0, { text: 'earlier prompt', quotes: [] })
    await settle()
    assert.ok(s.editingMessage.value, 'editing a message')
    assert.deepEqual(shown(s), { text: 'earlier prompt', quotes: [] })
    // The draft set aside is written before the other window's change comes
    // (one still waiting for its write here would win: the last edit wins).
    s.draftsStore.flush()

    await otherWindowStores({ [RUN]: draft('half-written', [quote('q1', 'added there')]) })
    assert.deepEqual(shown(s), { text: 'earlier prompt', quotes: [] }, 'the edit stays')
    s.cancelEditResend()
    await settle()
    assert.deepEqual(shown(s), { text: 'half-written', quotes: ['added there'] })
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('a draft another window stores with the same content leaves the composer as it is', T, async () => {
  const { d, otherWindowStores } = await mount()
  try {
    const s = d.session
    s.followUpInput.value = 'mine'
    await settle()
    s.draftsStore.flush()
    const quotesBefore = s.draftQuotes.value
    let writes = 0
    const stop = s.draftsStore.$onAction(({ name }) => { if (name === 'set') writes++ })
    await otherWindowStores({ ...stored(), other: draft('another session') })
    stop()
    assert.equal(s.followUpInput.value, 'mine')
    assert.equal(s.draftQuotes.value, quotesBefore, 'the composer is not refilled')
    assert.equal(writes, 0, 'nothing written back')
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('a draft stored during a send shows once the send ends, with a quote that came meanwhile on top, and both are saved', T, async () => {
  const { d, otherWindowStores } = await mount()
  try {
    const s = d.session
    s.sendingFollowUp.value = true
    await settle()
    await otherWindowStores({ [RUN]: draft('from the pop-out', [quote('q1', 'from the pop-out')]) })
    assert.deepEqual(shown(s), { text: '', quotes: [] }, 'not replaced during the send')
    // A file window quotes into the run on screen while the send is in flight.
    quoteAppend.appendDraftQuote(RUN, quote('q2', 'deferred'))
    await settle()
    s.sendingFollowUp.value = false
    await settle()
    assert.deepEqual(shown(s), { text: 'from the pop-out', quotes: ['from the pop-out', 'deferred'] })
    s.draftsStore.flush()
    assert.deepEqual(stored()[RUN].quotes.map((q) => q.excerpt), ['from the pop-out', 'deferred'])
    noErrors(d)
  } finally {
    await d.unmount()
  }
})
