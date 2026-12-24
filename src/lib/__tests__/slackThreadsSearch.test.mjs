// Slack threads: every reload of the list (event, focus, Reload, Retry, mount)
// passes the applied search text. The store keeps the last query, but the capture
// picker shares the store and resets it, so an empty fetchList() dropped the
// filter while the box still showed text. Static check: the repo has no
// component-mount tests.
// Run: node --test src/lib/__tests__/slackThreadsSearch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const PANE = new URL('../../components/slack/SlackThreadsPane.vue', import.meta.url)

test('SlackThreadsPane never reloads the list without the search text', () => {
  const src = readFileSync(PANE, 'utf8')
  assert.doesNotMatch(src, /fetchList\(\s*\)/)
  const calls = src.match(/fetchList\([^)]*\)/g) ?? []
  assert.ok(calls.length >= 4, `expected the pane's reload paths, found ${calls.length}`)
  for (const call of calls) assert.match(call, /fetchList\((q|appliedSearch|appliedSearch\.value)\)/)
})
