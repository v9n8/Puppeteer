// Unit tests for sideChatHideReturnsFocus in lib/sideChat.ts (SE-44: hiding the
// side chat panel hands focus to the main composer), plus source checks of the
// panel's call (no Vue harness here).
// Run: node --test src/lib/__tests__/sideChatHideFocus.test.mjs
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
const { sideChatHideReturnsFocus } = await import('../sideChat.ts')

const body = { name: 'body' }
const inside = { name: 'trash menu trigger' }
const outside = { name: 'sidebar row' }
const panel = { contains: (n) => n === inside }

test('focus inside the panel goes back to the main composer', () => {
  assert.equal(sideChatHideReturnsFocus(inside, body, panel, false), true)
})

test('focus already dropped to <body> (or nowhere) goes back to the main composer', () => {
  assert.equal(sideChatHideReturnsFocus(body, body, panel, false), true)
  assert.equal(sideChatHideReturnsFocus(null, body, panel, false), true)
})

test('focus elsewhere (the user clicked out) is left alone', () => {
  assert.equal(sideChatHideReturnsFocus(outside, body, panel, false), false)
  assert.equal(sideChatHideReturnsFocus(outside, body, null, false), false)
})

test('the side chat window has no main composer: never', () => {
  assert.equal(sideChatHideReturnsFocus(inside, body, panel, true), false)
  assert.equal(sideChatHideReturnsFocus(body, body, panel, true), false)
})

test('the panel hands focus to the composer only when its own state hides, before it unmounts', () => {
  const src = readFileSync(new URL('../../components/sessions/SideChatPanel.vue', import.meta.url), 'utf8')
  assert.match(src, /<aside v-if="state\?\.visible" ref="panelEl"/)
  assert.match(src, /sideChatHideReturnsFocus\(document\.activeElement, document\.body, panelEl\.value, IS_SIDE_CHAT_WINDOW\)/)
  assert.match(src, /focusIfLost\(\(\) => composerEl\.value\)/)
  // A session change swaps the state: not a hide of this panel.
  assert.match(src, /if \(st !== prev \|\| !was \|\| visible\) return/)
  assert.match(src, /\{ flush: 'pre' \}/)
})
