// Project › Model while the engine's default account needs a sign-in: the page lists the
// source Settings › Model shows (pickSettingsSource), so another ready account's models
// stay switchable, names that fallback like Settings does, and saving still keeps what
// only other scanned accounts list. Source checks plus the pure composition the page runs.
// Run: node --test src/lib/__tests__/projectModelsSource.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { otherScannedIds, pickSettingsSource, verifiedRows } from '../modelCatalog.ts'
import { discoveredOptions } from '../engineOptions.ts'
import { projectModelRows } from '../enabledModels.ts'

const PAGE = readFileSync(new URL('../../components/projects/ProjectModels.vue', import.meta.url), 'utf8')

test('the rows come from the source Settings › Model shows, not the active one', () => {
  assert.match(PAGE, /pickSettingsSource\(modelCatalog\.state, 'claude', claudeAccounts\.accounts\)/)
  assert.match(PAGE, /pickSettingsSource\(modelCatalog\.state, 'codex', codexAccounts\.accounts\)/)
  assert.match(PAGE, /verifiedRows\(modelCatalog\.state, engine, sources\.value\[engine\]\.key\)/)
  // The active-source getters are empty while the default needs a sign-in.
  assert.doesNotMatch(PAGE, /modelCatalog\.(claudeModels|codexModels)\b/)
})

test('the page loads the account lists the source choice reads', () => {
  assert.match(PAGE, /if \(!claudeAccounts\.loaded\) void claudeAccounts\.fetch\(\)/)
  assert.match(PAGE, /if \(!codexAccounts\.loaded\) void codexAccounts\.fetch\(\)/)
})

test('a fallback list is named with the Settings string in both modes, outside the rows', () => {
  assert.match(PAGE, /s\.fallback && s\.other && s\.needsLogin\s*\?\s*t\('modelSettings\.defaultAccount\.showing', \{ other: s\.other\.label, name: s\.needsLogin\.label \}\)/)
  const template = PAGE.slice(PAGE.indexOf('<template>'))
  assert.match(template, /<p v-if="showingNote\(e\)" class="[^"]*text-muted-foreground[^"]*">\{\{ showingNote\(e\) \}\}<\/p>/)
  const own = template.indexOf('<p v-if="showingNote(tab)"')
  const rows = template.indexOf('<div class="divide-y divide-border">')
  assert.ok(own > 0 && rows > own, 'the own-mode note sits before the rows block, not inside it')
  assert.match(template, /<p v-if="showingNote\(tab\)" class="[^"]*text-muted-foreground[^"]*">\{\{ showingNote\(tab\) \}\}<\/p>/)
  // Theme tokens only.
  assert.doesNotMatch(PAGE, /#[0-9a-fA-F]{3,8}\b|\b(text|bg|border)-(red|green|blue|yellow|amber|orange|gray|zinc|slate|neutral|white|black)\b/)
})

// ── The composition ProjectModels.vue runs per engine ──
const models = (...ids) => ids.map((value) => ({ value, label: value }))
const scanned = (key, ids) => ({
  account_key: key, account_label: key, source: 's', refreshed_at: '2026-12-12T00:00:00Z', models: models(...ids), lifetime: `${key}-1`,
})
const state = (byKey, activeKey = 'a', engine = 'claude') => ({
  byAccount: { claude: {}, codex: {}, [engine]: byKey },
  activeKey: { claude: 'default', codex: 'default', [engine]: activeKey },
})
const account = (id, status, isDefault = false) => ({ id, label: id.toUpperCase(), status, is_default: isDefault })
const view = (s, accounts, enabled = null, engine = 'claude') => {
  const source = pickSettingsSource(s, engine, accounts)
  const ids = discoveredOptions(verifiedRows(s, engine, source.key))
    .filter((o) => o.value)
    .map((o) => o.value)
  return { fallback: source.fallback, rows: projectModelRows(ids, enabled) }
}
const idsOf = (rows) => rows.map((r) => r.id)
// What the page read before: the active source's verified list.
const activeIds = (s, engine = 'claude') => discoveredOptions(verifiedRows(s, engine, s.activeKey[engine])).map((o) => o.value)

test('a default that needs a sign-in lists the ready account\'s models; off in Settings stays locked', () => {
  const s = state({ b: scanned('b', ['claude-b1', 'claude-b2']) })
  const v = view(s, [account('a', 'needs_login', true), account('b', 'ready')], ['claude-b1'])
  assert.equal(v.fallback, true)
  assert.deepEqual(v.rows, [
    { id: 'claude-b1', locked: false },
    { id: 'claude-b2', locked: true },
  ])
})

test('otherwise the rows are the active source\'s, as before, and no fallback is named', () => {
  const s = state({ a: scanned('a', ['claude-a1']), b: scanned('b', ['claude-b1']) })
  const cases = {
    'default ready': view(s, [account('a', 'ready', true), account('b', 'ready')]),
    'accounts not loaded yet': view(s, []),
  }
  for (const [name, v] of Object.entries(cases)) {
    assert.equal(v.fallback, false, name)
    assert.deepEqual(idsOf(v.rows), activeIds(s), name)
  }
  // Native CLI profile, no managed account.
  const native = state({ default: scanned('default', ['claude-n']) }, 'default')
  const n = view(native, [])
  assert.equal(n.fallback, false)
  assert.deepEqual(idsOf(n.rows), ['claude-n'])
  // Codex with its one ready account.
  const codex = state({ x1: scanned('x1', ['gpt-6.2-sol']) }, 'x1', 'codex')
  const c = view(codex, [account('x1', 'ready', true)], null, 'codex')
  assert.equal(c.fallback, false)
  assert.deepEqual(idsOf(c.rows), activeIds(codex, 'codex'))
})

test('no ready account with a list shows nothing and names no fallback', () => {
  const none = view(state({}), [account('a', 'needs_login', true), account('b', 'ready')])
  assert.deepEqual(none, { fallback: false, rows: [] })
  const codexAlone = view(state({}, 'x1', 'codex'), [account('x1', 'needs_login', true)], null, 'codex')
  assert.deepEqual(codexAlone, { fallback: false, rows: [] })
})

test('saving from the fallback list keeps a third account\'s only models, never a shown one twice', () => {
  const s = state({ b: scanned('b', ['claude-x', 'claude-b']), c: scanned('c', ['claude-x', 'claude-c']) })
  const shown = idsOf(view(s, [account('a', 'needs_login', true), account('b', 'ready'), account('c', 'ready')]).rows)
  assert.deepEqual(shown, ['claude-x', 'claude-b'])
  assert.deepEqual(otherScannedIds(s, 'claude', shown), ['claude-c'])
})
