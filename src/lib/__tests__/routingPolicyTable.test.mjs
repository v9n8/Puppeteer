// The routing table card (Settings › Routing): an engine switch, Default /
// Minimum model and effort cells, no Source column, a counter of cells still to
// choose that blocks Save, one toast per cleared Minimum, and a dot on the cells
// the current version changed. Static check on the two components: the repo
// has no component-mount tests; the logic is tested in routingTableEdit.test.mjs.
// Run: node --test src/lib/__tests__/routingPolicyTable.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, statSync } from 'node:fs'

const strip = (text) =>
  text.replace(/<!--[\s\S]*?-->/g, '').replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '')
const url = (name) => new URL(`../../components/settings/${name}`, import.meta.url)
const card = strip(readFileSync(url('RoutingPolicyTable.vue'), 'utf8'))
const cells = strip(readFileSync(url('RoutingTierCells.vue'), 'utf8'))

test('the card edits through the table edit module and an engine switch', () => {
  assert.match(card, /from '@\/lib\/routingTableEdit'/)
  assert.match(card, /<SegmentedControl[^>]*\bradio\b/)
  assert.match(card, /routing\.table\.engines\.codex', \{[^}]*\btotal\b/)
  assert.doesNotMatch(card, /localStorage|setSetting|set_setting/, 'the engine is not saved')
})

test('the Source column, the conflict line and the one-select cells are gone', () => {
  for (const gone of ['rowSources', 'Badge', 'problems.below_floor', 'routing.table.off', 'claudeTierChoices', 'COLUMNS']) {
    assert.ok(!card.includes(gone), gone)
  }
  assert.match(card, /routing\.table\.created/)
})

test('Save waits for every cell to be chosen and says why', () => {
  assert.match(card, /<Button[^>]*:title="[^"]+"[^>]*@click="save"/)
  assert.match(card, /t\('routing\.table\.chooseLeft', \{ n: left(\.value)? \}, left(\.value)?\)/)
  assert.match(card, /toast\.info\([\s\S]*?, 4000\)/)
  assert.match(card, /clearedMinimumEffort/)
})

test('the cells: a dot readers can reach, invalid cells, names per column', () => {
  assert.match(cells, /role="img"[^>]*:aria-label="dot"|:aria-label="dot"[^>]*role="img"/)
  assert.match(cells, /:invalid="/)
  assert.match(cells, /routing\.table\.columns\.model/)
  assert.match(cells, /routing\.table\.columns\.effort/)
  assert.match(cells, /\blocked\b/)
})

test('the Codex Minimum is a real side: locked only on a row without Codex, kept or cleared with its Default', () => {
  assert.doesNotMatch(card, /\slocked\b(?!=)/, 'no unbound locked prop')
  assert.match(card, /:locked="lockedSide\(r, s\)"/)
  assert.match(card, /function lockedSide[\s\S]*?engine\.value === 'codex' && s === 'floor' && !r\.codex/)
  assert.match(card, /codexKeepOrClear\(/)
  assert.match(card, /keepInRow\(/)
})

test('theme tokens only, files stay small', () => {
  for (const [name, text] of [['RoutingPolicyTable.vue', card], ['RoutingTierCells.vue', cells]]) {
    assert.doesNotMatch(text, /#[0-9a-fA-F]{3,6}\b|rgb\(/, name)
    assert.ok(statSync(url(name)).size < 32000, name)
  }
})
