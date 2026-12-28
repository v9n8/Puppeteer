// Source-scan tests for GoogleAccountsSettings.vue: errors of the account-row actions must reach the row.
// Run: node --test src/lib/__tests__/googleAccountsSettings.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const src = readFileSync(new URL('../../components/settings/GoogleAccountsSettings.vue', import.meta.url), 'utf8')

// Body of `async function <name>(`, up to the next top-level function or comment.
function body(name) {
  const start = src.indexOf(`function ${name}(`)
  assert.ok(start >= 0, `${name} exists`)
  const end = src.slice(start + 1).search(/\n(?:async function |function |\/\/ ---)/)
  return src.slice(start, end < 0 ? undefined : start + 1 + end)
}

for (const name of ['removeGoogleAccount', 'saveGoogleRename', 'makeGoogleDefault']) {
  test(`${name} reports its error on the account row, not the add form`, () => {
    const fn = body(name)
    assert.ok(!fn.includes('googleError.value ='), 'no googleError write')
    assert.ok(fn.includes('googleAccountError.value[acc.id] = backendErrorText(e, t)'), 'writes the row error')
    assert.ok(fn.includes("googleAccountError.value[acc.id] = ''"), 'clears the old row error')
  })
}

test('the row error line shows in rename mode too', () => {
  const elseTpl = src.indexOf('<template v-else>', src.indexOf('v-for="acc in shown"'))
  const line = src.indexOf('v-if="googleAccountError[acc.id]"')
  assert.ok(elseTpl >= 0 && line > elseTpl, 'error line is after the v-else template')
})

test('Validate maps the invalid-client sentinel through googleSignInErrorText', () => {
  const fn = body('handleValidateGoogle')
  assert.ok(fn.includes('googleSignInErrorText('))
  assert.ok(!fn.includes('googleAccountError.value[id] = String(e)'))
})

test('a failed rename error is cleared on the early return and on Cancel', () => {
  const fn = body('saveGoogleRename')
  const clear = fn.indexOf("googleAccountError.value[acc.id] = ''")
  assert.ok(clear >= 0 && clear < fn.indexOf('return'), 'cleared before the early return')
  assert.match(src, /@click="googleEditing = null; googleAccountError\[acc\.id\] = ''"/)
})
