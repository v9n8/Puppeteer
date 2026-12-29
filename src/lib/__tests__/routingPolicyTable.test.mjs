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
  // Long text: as long as an error toast.
  assert.match(card, /toast\.info\([\s\S]*?, ERROR_TOAST_MIN_MS\)/)
  assert.doesNotMatch(card, /, 4000\)/)
  assert.match(card, /clearedMinimumEffort/)
})

test('each engine tab says how many of its cells are left to choose', () => {
  assert.match(card, /chooseCountByEngine\(/)
  assert.match(card, /routing\.table\.engines\.toChoose/)
  const locale = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/routing.json`, import.meta.url), 'utf8'))
  for (const lang of ['en', 'vi']) {
    const tbl = locale(lang).table
    for (const v of [tbl.engines.toChoose, tbl.discardTitle, tbl.discardMessage, tbl.discard]) {
      assert.ok(typeof v === 'string' && v.trim(), `${lang}: ${v}`)
    }
  }
})

test('Esc and Cancel ask before throwing a changed draft away', () => {
  const esc = card.match(/function onEsc[\s\S]*?\n\}/)[0]
  assert.doesNotMatch(esc, /stopEdit\(\)/)
  assert.match(esc, /requestStop\(/)
  assert.match(card, /<Button[^>]*@click="requestStop"[^>]*>\{\{ t\('routing\.table\.cancel'\)/)
  assert.doesNotMatch(card, /@click="stopEdit"/)
  assert.match(card, /function requestStop[\s\S]*?draftChanged\([\s\S]*?confirm\(\{[\s\S]*?routing\.table\.discardTitle[\s\S]*?variant: 'destructive',\s*focusCancel: true/)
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
  assert.match(card, /function lockedSide[\s\S]*?engine\.value === 'codex' && s === 'floor' && \(?!r\.codex/)
  assert.match(card, /codexKeepOrClear\(/)
  assert.match(card, /keepInRow\(/)
})

test('the Codex Default offers "Same as the session"; its Minimum is locked for it', () => {
  assert.match(cells, /sessionLabel\?: string/)
  assert.match(cells, /value: CODEX_SESSION, label: props\.sessionLabel/)
  assert.match(cells, /side\.model === CODEX_SESSION \? sessionLabel/, 'the view shows the label, not the sentinel')
  assert.match(cells, /keepLabel\(/)
  assert.match(card, /:session-label="sessionLabel\(s\)"/)
  assert.match(card, /function sessionLabel[\s\S]*?engine\.value === 'codex' && s === 'tier'[\s\S]*?routing\.table\.sameAsSession/)
  assert.match(card, /function lockedSide[\s\S]*?r\.codex\.model === CODEX_SESSION/)
  assert.match(card, /sideText\(dot\.before, /)
  const locale = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/routing.json`, import.meta.url), 'utf8'))
  assert.equal(locale('en').table.sameAsSession, 'Same as the session')
  assert.equal(locale('vi').table.sameAsSession, 'Giống session')
})

test('theme tokens only, files stay small', () => {
  for (const [name, text] of [['RoutingPolicyTable.vue', card], ['RoutingTierCells.vue', cells]]) {
    assert.doesNotMatch(text, /#[0-9a-fA-F]{3,6}\b|rgb\(/, name)
    assert.ok(statSync(url(name)).size < 32000, name)
  }
})
