// "Ask on the side" on a selection in the main session's log (SE-14): source-level
// checks of the wiring the pure rules (selectionSurface.test.mjs, quote.test.mjs)
// cannot reach, in the style of quoteNoteRequired.test.mjs.
// Run: node --test src/lib/__tests__/sideChatAskSide.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

/** The body of `async function <name>(...)` in `src` (up to its closing brace at two-space indent). */
function body(src, name) {
  const m = src.match(new RegExp(`async function ${name}\\([^)]*\\)[^{]*\\{([\\s\\S]*?)\\n  \\}`))
  assert.ok(m, `${name} not found`)
  return m[1]
}

test('openDraft: a new tab whose draft gets the quote under the key its composer reads; nothing is sent', () => {
  const src = read('../../components/sessions/useSideChat.ts')
  const fn = body(src, 'openDraft')
  assert.match(fn, /await newTab\(picks\)/)
  assert.match(fn, /if \(typeof made === 'string'\) return made/)
  assert.match(fn, /return 'made'/)
  assert.match(fn, /appendDraftQuote\(sideChatTabDraftKey\(/)
  for (const sent of [/\bsend\(/, /\bsendTo\(/, /\bdeliver\(/, /\bask\(/, /\bheld\b/, /clipboard/]) assert.doesNotMatch(fn, sent)
  assert.match(src, /\n {4}openDraft,|, openDraft[,\s]/, 'openDraft is part of the api')
})

test('newTab says why no tab was made: a failed list was already reported, a switch is no failure', () => {
  const fn = body(read('../../components/sessions/useSideChat.ts'), 'newTab')
  assert.match(fn, /if \(!id \|\| !available\.value\) return 'failed'/)
  assert.match(fn, /if \(!\(await loadedOrToast\(id\)\)\) return 'reported'/)
  assert.match(fn, /if \(currentRunId\.value !== id\) return 'skipped'/)
})

test('the side chat registers "Ask on the side" in the main window only, on the main log surface', () => {
  const src = read('../../components/sessions/useSideChat.ts')
  const reg = src.match(/if \(!isSessionWindow\) \{[\s\S]*?selectionAskSide\.value = askSide[\s\S]*?\n {2}\}/)
  assert.ok(reg, 'registration sits under !isSessionWindow')
  assert.match(reg[0], /surface: selectionSurface\.surface/)
  assert.match(reg[0], /available: \(\) => available\.value/)
  assert.match(reg[0], /await selectionQuote\(id, text, anchor\)/)
  assert.match(reg[0], /if \(!id \|\| !available\.value\) return 'failed'/)
  assert.match(reg[0], /currentRunId\.value !== id\) return 'skipped'/)
  assert.match(reg[0], /return openDraft\(q\)/)
  assert.match(reg[0], /onBeforeUnmount\(\(\) => \{\s*if \(selectionAskSide\.value === askSide\) selectionAskSide\.value = null/)
})

test('useSelectionSurface hands back the surface it registered (the side chat names it)', () => {
  const src = read('../../composables/useSelectionSurface.ts')
  assert.match(src, /return \{ dismiss, surface \}/)
  assert.match(src, /export const selectionAskSide = shallowRef<SelectionAskSide \| null>\(null\)/)
})

test('the toolbar shows it through canAskSideOn and toasts only for an unreported failure', () => {
  const src = read('../../components/SelectionToolbar.vue')
  assert.match(src, /askSide: canAskSideOn\(selectionAskSide\.value, surface\) \? selectionAskSide\.value : null/)
  assert.match(src, /canAskSide: b\.askSide !== null/)
  assert.match(src, /askSide: MessagesSquare/)
  assert.match(src, /case 'askSide':[\s\S]*?askSideFailedToast\(await b\.askSide\.ask\(b\.text, anchorFromRange\(b\.range\)\)\)\) toast\.error\(t\('selection\.askSideFailed'\)\)[\s\S]*?break/)
})

test('the side chat panel and the fullscreen view never offer it (surfaces of their own)', () => {
  for (const p of ['../../components/sessions/SideChatPanel.vue', '../../components/sessions/MessageFullscreen.vue']) {
    assert.doesNotMatch(read(p), /askSide/, p)
  }
})

test('every new string has en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const s = json(`../../i18n/locales/${lang}/selection.json`)
    for (const key of ['askSide', 'askSideTitle', 'askSideFailed']) assert.ok(s[key]?.trim(), `${lang} ${key}`)
  }
})
