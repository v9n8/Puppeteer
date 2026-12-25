// QO-T55: the Settings search sets the Limits tab before it opens the section (no flash
// of the old tab, and the row must be visible to reveal). When the leave is refused
// (unsaved Memory / MCP draft, user stays), the tab the user last left Limits on comes
// back, because Limits keeps its last tab on purpose (source-level, like
// routingSettingsTabs.test.mjs).
// Run: node --test src/lib/__tests__/limitsSearchTab.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const view = readFileSync(new URL('../../views/SettingsView.vue', import.meta.url), 'utf8')
const fn = view.slice(view.indexOf('async function openSearchResult'), view.indexOf('\n}\n', view.indexOf('async function openSearchResult')))

test('a search the user refuses to leave for puts the previous Limits tab back', () => {
  const saved = fn.search(/const prevLimitsTab = limitsTab\.value/)
  const set = fn.indexOf('limitsTab.value = entry.tab as LimitsTab')
  const opened = fn.indexOf('await openPlace(next)')
  const undo = fn.search(/if \(entry\.section === 'limits' && activeSection\.value !== 'limits'\) limitsTab\.value = prevLimitsTab/)
  assert.ok(saved >= 0, 'the previous Limits tab is captured in openSearchResult')
  assert.ok(set > saved, 'captured before the search sets it')
  assert.ok(opened > set, 'the tab is still set before openPlace')
  assert.ok(undo > opened, 'the tab is restored after openPlace when Limits did not open')
})
