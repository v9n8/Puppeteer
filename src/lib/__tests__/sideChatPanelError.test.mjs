// The side chat's open error: read out when it shows, with a Retry, in the UI language.
// Run: node --test src/lib/__tests__/sideChatPanelError.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('the open error is an alert with a Retry that takes the retry path', () => {
  const panel = read('components/sessions/SideChatPanel.vue')
  const branch = panel.match(/<div v-else-if="tab\?\.phase === 'error'"[\s\S]*?<\/div>/)?.[0] ?? ''
  assert.match(branch, /role="alert"/)
  assert.match(branch, /\{\{ tab\.error \}\}/)
  assert.match(branch, /<Button[^>]*@click="show\(\)"[^>]*>\{\{ t\('common\.retry'\) \}\}<\/Button>/)
  assert.match(panel, /const \{[^}]*\bshow\b[^}]*\} = useSideChat\(\)/)
})

test('an uncoded open error reads through backendErrorText, not as raw text', () => {
  const composable = read('components/sessions/useSideChat.ts')
  assert.match(composable, /now\.error = msg \? t\(msg\) : backendErrorText\(e, t\)/)
  assert.doesNotMatch(composable, /now\.error = .*String\(e\)/)
})
