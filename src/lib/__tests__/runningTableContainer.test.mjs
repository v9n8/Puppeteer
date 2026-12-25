import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const tab = readFileSync(new URL('../../components/running/RunningSessionsTab.vue', import.meta.url), 'utf8')

// The minimum window is 900px, so a viewport breakpoint at 901px never fired; the
// table has to fold its columns by its own width (the sidebar changes it too).
test('Running table folds its columns by the card width, not the viewport', () => {
  assert.doesNotMatch(tab, /max-\[901px\]/)
  assert.match(tab, /class="@container rounded-card border border-border bg-card"/)
  assert.equal((tab.match(/@max-\[60rem\]:/g) ?? []).length, 25)
})

test('Running table card and header use the radius and height tokens', () => {
  assert.doesNotMatch(tab, /rounded-(?:t-)?\[10px\]/)
  assert.doesNotMatch(tab, /style="height: 36px"/)
  const header = tab.match(/<!-- Header -->\s*<div class="([^"]*)">/)?.[1] ?? ''
  assert.match(header, /\brounded-t-card\b/)
  assert.match(header, /\bh-9\b/)
})
