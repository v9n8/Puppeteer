// AO-09: after an inline rename ends by keyboard, focus goes back to the rename button
// (session name button) instead of falling to <body>. A blur-commit
// must not steal focus from wherever the user clicked.
// Source-scan checks.
// Run: node --test src/lib/__tests__/renameFocusReturn.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

// Text between the first `{` after `head` and its matching `}`.
function bodyOf(src, head) {
  const at = src.indexOf(head)
  assert.ok(at >= 0, `found ${head}`)
  const open = src.indexOf('{', at)
  let depth = 0
  for (let i = open; i < src.length; i++) {
    if (src[i] === '{') depth++
    else if (src[i] === '}' && --depth === 0) return src.slice(open + 1, i)
  }
  return assert.fail(`unbalanced braces after ${head}`)
}

const RETURN = (el) => `returnFocusFrom(null, ${el}, document, { lostToBody: true })`

test('Session title: save and cancel return focus to the name button, a session switch does not', () => {
  const src = read('components/sessions/SessionTitle.vue')
  assert.match(src, /import \{ returnFocusFrom \} from '@\/lib\/dialogFocus'/)
  const tag = src.match(/<button\b(?:[^>"']|"[^"]*"|'[^']*')*>/g)?.find((t) => t.includes('@click="start"'))
  assert.ok(tag?.includes('ref="nameBtn"'), 'the name button carries the ref')
  assert.ok(bodyOf(src, 'function returnFocus').includes(RETURN('nameBtn.value')), 'lostToBody return on the name button')
  assert.ok(bodyOf(src, 'function cancel').includes('returnFocus'), 'cancel returns focus')
  assert.ok(bodyOf(src, 'async function save').includes('returnFocus'), 'save returns focus')
  assert.match(src, /watch\(\(\) => currentRun\.value\?\.id, reset\)/, 'switching session only resets')
})
