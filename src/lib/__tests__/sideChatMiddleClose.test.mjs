// A middle click on a side chat tab closes it the way ⋯ → Close does (SE-61).
// Run: node --test src/lib/__tests__/sideChatMiddleClose.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { register } from 'node:module'

// sideChat.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { newSideChatTab, removeSideChatTab, sideChatTrashStep } = await import('../sideChat.ts')
const { clip } = await import('../windowNames.ts')

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const tabs = read('../../components/sessions/SideChatTabs.vue')
const composable = read('../../components/sessions/useSideChat.ts')

const picks = { model: 'm', offModel: '', effort: 'low', account: '', style: '', mode: 'auto' }
const tab = (key, over = {}) => ({ ...newSideChatTab(key, picks, null), phase: 'open', ...over })

test('a tab with a side chat asks first; one still opening, waiting or failed just goes', () => {
  assert.equal(sideChatTrashStep(tab('a', { side: { id: 's1', prompt: 'hi' } })), 'confirm')
  assert.equal(sideChatTrashStep(tab('a', { side: { id: 's1', prompt: null } })), 'confirm')
  assert.equal(sideChatTrashStep(tab('b', { phase: 'opening' })), 'drop')
  assert.equal(sideChatTrashStep(tab('c', { phase: 'wait' })), 'drop')
  assert.equal(sideChatTrashStep(tab('d', { error: 'fork failed' })), 'drop')
})

test('closing a tab that is not the active one keeps the selection', () => {
  const abc = [tab('a'), tab('b'), tab('c')]
  assert.equal(removeSideChatTab(abc, 'a', 'b').activeKey, 'b')
  assert.equal(removeSideChatTab(abc, 'c', 'b').activeKey, 'b')
  // The active one closed: its right neighbour, as before.
  assert.equal(removeSideChatTab(abc, 'b', 'b').activeKey, 'c')
})

test('the dialog names the tab: a long title is cut with an ellipsis, a short one kept', () => {
  assert.equal(clip('Why does the build fail?'), 'Why does the build fail?')
  const long = clip('x'.repeat(500))
  assert.equal(long.length, 60)
  assert.ok(long.endsWith('…'))
})

test('wiring: the tab button closes on a middle click, without autoscroll or selecting it', () => {
  const button = tabs.slice(tabs.indexOf('role="tab"'), tabs.indexOf('</button>'))
  assert.match(button, /@mousedown\.middle\.prevent\n/)
  assert.match(button, /@auxclick\.middle="onTrash\(at\)"/)
  // Only a left click selects (a middle click fires auxclick, not click).
  assert.match(button, /@click="selectTab\(at\.key\)"/)
  assert.doesNotMatch(button, /@(click|mousedown|auxclick)\.middle="[^"]*selectTab/)
})

test('wiring: one close path for the menu, X and a middle click, for the tab given', () => {
  assert.match(tabs, /async function onTrash\(at: SideChatTab\) \{/)
  const body = tabs.slice(tabs.indexOf('async function onTrash'), tabs.indexOf('// Keyboard:'))
  assert.doesNotMatch(body, /tab\.value/)
  assert.match(body, /sideChatTrashStep\(at\) === 'drop' \|\| await confirm\(/)
  assert.match(body, /title: t\('run\.sideChat\.trashTitle', \{ name: clip\(titleOf\(at\)\) \}\)/)
  assert.match(body, /if \(ok\) await trash\(at\.key\)/)
  assert.equal((tabs.match(/@click="onTrash\(tab\)"/g) ?? []).length, 2)
  assert.doesNotMatch(tabs, /@click="onTrash"/)
})

test('wiring: trash(key) stops that tab\'s own running turn before archiving, whichever tab is active', () => {
  const body = composable.slice(composable.indexOf('async function trash(key: string)'), composable.indexOf('async function keep()'))
  assert.match(body, /const at = st\?\.tabs\.find\(\(x\) => x\.key === key\)/)
  assert.match(body, /if \(tabRunning\(at\)\) await stopTurn\(s\)\s*\n\s*await store\.close\(s\.id\)/)
  assert.doesNotMatch(body, /tab\.value/)
})

test('strings: the close dialog title names the tab in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const side = JSON.parse(read(`../../i18n/locales/${lang}/run.json`)).sideChat
    assert.match(side.trashTitle, /\{name\}/, `${lang} sideChat.trashTitle has {name}`)
  }
})
