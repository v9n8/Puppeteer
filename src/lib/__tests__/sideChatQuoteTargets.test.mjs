// The side chat's two Quote buttons (SE-50), pinned in the source: Quote goes
// to the side chat's own composer, Quote to main session to the main one, and
// every switch over the bar's / the turn row's actions handles the second one
// (a missing case compiles and the button silently does nothing).
// Run: node --test src/lib/__tests__/sideChatQuoteTargets.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

test('the side chat panel declares both Quote targets', () => {
  const panel = read('../../components/sessions/SideChatPanel.vue')
  assert.match(panel, /allow: \{[^}]*quoteMain: true/)
  assert.match(panel, /quoteTarget: \(\) => \(side\.value \? \{ label: t\('run\.sideChat\.title'\), append: quoteHere \}/)
  assert.match(panel, /quoteMainTarget: \(\) => \(side\.value \? \{ label: t\('run\.sideChat\.mainSession'\), append: bringBack \}/)
})

test("Quote puts the side chat's own quote in the active tab's composer and moves the caret there", () => {
  const src = read('../../components/sessions/useSideChat.ts')
  const body = src.slice(src.indexOf('function quoteHere('), src.indexOf('async function addToSession('))
  assert.ok(body.includes('appendDraftQuote(sideChatTabDraftKey(at), sideChatOwnQuote('), 'quoteHere')
  assert.ok(body.includes('st.focusSeq++'), 'quoteHere focus')
  assert.match(src, /bringBack, quoteHere,/)
})

test('the bar and the turn row both run Quote to main session', () => {
  for (const file of ['../../components/SelectionToolbar.vue', '../../components/StreamLog.vue']) {
    assert.match(read(file), /case 'quote':\s*case 'quoteMain':/, file)
  }
  assert.ok(read('../../components/SelectionToolbar.vue').includes('quoteMainTarget: surface.quoteMainTarget?.() ?? null'))
  assert.ok(read('../../components/StreamLog.vue').includes("quoteMainLabel: computed(() => quoteTargetFor(owner.value, 'quoteMain')"))
})

test('both icon maps have an icon for Quote to main session', () => {
  assert.match(read('../../components/SelectionToolbar.vue'), /quoteMain: CornerUpLeft,/)
  assert.match(read('../../components/sessions/MsgActions.vue'), /quoteMain: CornerUpLeft,/)
})

test('the labels of Quote to main session exist in every locale', () => {
  for (const lang of ['en', 'vi']) {
    const selection = JSON.parse(read(`../../i18n/locales/${lang}/selection.json`))
    const streamLog = JSON.parse(read(`../../i18n/locales/${lang}/streamLog.json`))
    const run = JSON.parse(read(`../../i18n/locales/${lang}/run.json`))
    for (const v of [selection.quoteMain, selection.quoteMainTitle, streamLog.turn.quoteMain, run.sideChat.mainSession]) {
      assert.equal(typeof v, 'string', lang)
      assert.ok(v.length > 0, lang)
    }
    assert.equal(run.sideChat.bringBack, undefined, lang)
  }
})
