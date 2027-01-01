import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { discoveredOptions } from '../engineOptions.ts'
import { filterPickerModels, modelLabels } from '../modelPicker.ts'
import {
  launchSelection, offeredPickerRows, parsePick, pickerModelRows, pickValue, sameSelection, sessionModelGroups, sessionPickerEngines,
  sessionSelection,
} from '../sessionSelection.ts'

const large = 'claude-opus-5-5[1m]'
const small = 'claude-opus-5-5'
const sol = 'gpt-6.2-sol'
const accounts = { claude: 'project-claude', codex: 'codex-login' }
const catalog = {
  defaultModel: (engine, project) => engine === 'codex' ? sol : project === 'p' ? large : small,
  offered: engine => (engine === 'claude' ? [small, large] : [sol]).map(value => ({ value })),
}
const draft = { id: 'draft', project_id: 'p', status: 'fetched', engine: 'codex' }

for (const [engine, model] of [['codex', sol], ['claude', small]]) {
  test(`new draft after ${model} shows and dispatches the project selection`, () => {
    const picks = { previous: { engine, model } }
    const resolve = row => sessionSelection(row, picks, 'claude', accounts, catalog)
    const previous = resolve({ ...draft, id: 'previous' })
    assert.deepEqual(launchSelection(previous), { engineOverride: engine, modelOverride: model, expectedAccountId: accounts[engine] })
    const fresh = resolve(draft)
    assert.deepEqual(fresh, { runId: 'draft', projectId: 'p', engine: 'claude', accountId: 'project-claude', model: large, locked: false, ready: true })
    assert.deepEqual(launchSelection(fresh), { engineOverride: 'claude', modelOverride: large, expectedAccountId: 'project-claude' })
    assert.deepEqual(resolve({ ...draft, id: 'previous' }), previous)
    assert.equal(sameSelection(previous, fresh), false)
  })
}

test('ordinary creation does not pass the open draft choice to the store', () => {
  const read = name => readFileSync(new URL(name, import.meta.url), 'utf8')
  assert.match(read('../../components/sessions/useRunComposer.ts'), /async function handleNewSession\(\) \{\s*await createSession\(\)/)
  for (const path of ['useProjectSwitcher', 'useMainWindowEvents']) {
    assert.match(read(`../../composables/${path}.ts`), /createSessionRun\(projectId\)/)
  }
  assert.match(read('../../components/sessions/useRunSession.ts'), /registerMenuAction\('file.newSession',[\s\S]*?handleNewSession\(\)/)
})

test('untouched drafts follow changed defaults and a late restore cannot dispatch a different tuple', () => {
  const prev = sessionSelection(draft, {}, 'claude', accounts, catalog)
  const inherited = sessionSelection(draft, {}, 'codex', accounts, catalog)
  assert.equal(inherited.model, sol)
  assert.equal(sameSelection(prev, inherited), false)
  const moved = sessionSelection({ ...draft, project_id: 'second' }, {}, 'claude', { ...accounts, claude: null }, catalog)
  assert.equal(moved.model, small)
  assert.equal(launchSelection(moved).expectedAccountId, '')
  assert.equal(sameSelection(prev, moved), false)
  const changed = sessionSelection({ ...draft, claude_account_id: 'other' }, {}, 'claude', accounts, catalog)
  assert.equal(sameSelection(prev, changed), false)
  assert.equal(sameSelection(prev, null), false)
})

// ── The session menu ─────────────────────────────────────────────────────────
const labels = { claude: 'Claude', codex: 'Codex' }
const menuCatalog = (lists) => ({
  defaultModel: (engine, _p, account) => (lists[`${engine}:${account}`] ?? [])[0] ?? null,
  offered: (engine, _c, _p, account) => (lists[`${engine}:${account}`] ?? []).map((value) => ({ value, label: value })),
})
const both = menuCatalog({ 'claude:project-claude': [large, small], 'codex:codex-login': [sol] })
const selectable = (options) => options.filter((o) => !o.header).map((o) => o.value)

test('menu values carry the engine and the full ID, suffixes kept', () => {
  assert.equal(pickValue('claude', large), 'claude:claude-opus-5-5[1m]')
  assert.deepEqual(parsePick('claude:claude-opus-5-5[1m]'), { engine: 'claude', model: large })
  assert.deepEqual(parsePick('claude:us.anthropic.claude-x-v1:0'), { engine: 'claude', model: 'us.anthropic.claude-x-v1:0' })
  assert.equal(parsePick('__group:claude'), null)
  assert.equal(parsePick(''), null)
})

test('a draft lists every engine with eligible models; a started session only its own', () => {
  const choice = sessionSelection(draft, {}, 'claude', accounts, both)
  const menu = sessionModelGroups(choice, draft, accounts, both, labels)
  assert.deepEqual(selectable(menu), [`claude:${large}`, `claude:${small}`, `codex:${sol}`])
  assert.deepEqual(menu.filter((o) => o.header).map((o) => o.label), ['Claude', 'Codex'])
  assert.deepEqual(menu.filter((o) => o.isDefault).map((o) => o.value), [`claude:${large}`, `codex:${sol}`])
  assert.ok(!menu.some((o) => o.value === '' || /default/i.test(o.label)), 'no Default row')
  for (const [engine, model] of [['claude', large], ['codex', sol]]) {
    const started = { ...draft, engine, model, started_at: 't' }
    const locked = sessionSelection(started, {}, 'claude', accounts, both)
    assert.equal(locked.engine, engine)
    assert.deepEqual(new Set(sessionModelGroups(locked, started, accounts, both, labels).filter((o) => !o.header).map((o) => o.engine)), new Set([engine]))
    // A pick of the other engine cannot move a started session.
    assert.equal(sessionSelection(started, { draft: { engine: engine === 'claude' ? 'codex' : 'claude', model: 'x' } }, 'claude', accounts, both).engine, engine)
  }
})

test('zero, one and two eligible engines', () => {
  const none = menuCatalog({})
  const empty = sessionSelection(draft, {}, 'claude', accounts, none)
  assert.equal(empty.ready, false)
  assert.equal(empty.model, '')
  assert.deepEqual(sessionModelGroups(empty, draft, accounts, none, labels), [])
  const codexOnly = menuCatalog({ 'codex:codex-login': [sol] })
  const moved = sessionSelection(draft, {}, 'claude', accounts, codexOnly)
  assert.deepEqual([moved.engine, moved.model, moved.ready], ['codex', sol, true])
  assert.deepEqual(selectable(sessionModelGroups(moved, draft, accounts, codexOnly, labels)), [`codex:${sol}`])
  assert.equal(selectable(sessionModelGroups(sessionSelection(draft, {}, 'claude', accounts, both), draft, accounts, both, labels)).length, 3)
})

test('same display name under two engines stays two distinct choices', () => {
  const twin = {
    defaultModel: () => 'shared',
    offered: () => [{ value: 'shared', label: 'shared', description: 'Same name' }],
  }
  const menu = sessionModelGroups(sessionSelection(draft, {}, 'claude', accounts, twin), draft, accounts, twin, labels)
  assert.deepEqual(selectable(menu), ['claude:shared', 'codex:shared'])
  assert.deepEqual(parsePick(menu.at(-1).value), { engine: 'codex', model: 'shared' })
})

// ── The composer's model picker ──────────────────────────────────────────────
test('picker rows: the session menu without its headers, the pick split into engine and bare ID', () => {
  const choice = sessionSelection(draft, {}, 'claude', accounts, both)
  const menu = sessionModelGroups(choice, draft, accounts, both, labels)
  assert.deepEqual(pickerModelRows(menu), [
    { engine: 'claude', id: large, displayName: undefined, isDefault: true },
    { engine: 'claude', id: small, displayName: undefined, isDefault: false },
    { engine: 'codex', id: sol, displayName: undefined, isDefault: true },
  ])
  // The catalog's display name goes through as is, the description does not; the ID keeps its own colons.
  assert.deepEqual(pickerModelRows([
    { value: '__group:claude', label: 'Claude', header: true },
    { value: 'claude:us.anthropic.claude-x-v1:0', label: 'x', description: 'A sentence.', displayName: 'Opus 5.5 (1M)' },
    { value: 'no-engine', label: 'broken' },
  ]), [{ engine: 'claude', id: 'us.anthropic.claude-x-v1:0', displayName: 'Opus 5.5 (1M)', isDefault: false }])
  assert.deepEqual(pickerModelRows([]), [])
})

// Catalog rows as the CLIs send them: Codex names the model and adds a sentence,
// Claude sends only the name.
const astra = { value: 'gpt-6.3-astra', label: 'GPT-6.3-Astra', description: 'Our most capable and intuitive model.' }
const terra = { value: 'gpt-6.1-terra', label: 'GPT-6.1 Terra', description: 'Efficient model that excels at visual understanding and computer use.' }
const named = {
  defaultModel: (engine) => engine === 'codex' ? astra.value : large,
  offered: (engine) => discoveredOptions(engine === 'codex'
    ? [astra, terra]
    : [{ value: large, label: 'Opus 5.5 (1M)' }, { value: small, label: 'Claude Opus 5.5' }]),
}

test('picker rows name each model by its catalog display name, for both engines', () => {
  const rows = pickerModelRows(sessionModelGroups(sessionSelection(draft, {}, 'claude', accounts, named), draft, accounts, named, labels))
  const row = (id) => rows.find((r) => r.id === id)
  assert.deepEqual(modelLabels(row(astra.value)), { full: 'GPT-6.3-Astra', short: 'GPT-6.3-Astra' })
  assert.deepEqual(modelLabels(row(terra.value)), { full: 'GPT-6.1 Terra', short: 'GPT-6.1 Terra' })
  assert.deepEqual(modelLabels(row(large)), { full: 'Opus 5.5 (1M)', short: 'Opus 5.5 (1M)' })
  assert.deepEqual(modelLabels(row(small)), { full: 'Claude Opus 5.5', short: 'Opus 5.5' })
  assert.deepEqual(filterPickerModels(rows, '6.1 terra').map((r) => r.id), [terra.value])
  assert.deepEqual(filterPickerModels(rows, 'gpt-6.1-terra').map((r) => r.id), [terra.value])
})

test('side chat picker rows: one engine\'s offered models with their display names, ★ on the default', () => {
  const rows = offeredPickerRows('codex', discoveredOptions([astra, terra]), astra.value)
  assert.deepEqual(rows, [
    { engine: 'codex', id: 'gpt-6.3-astra', displayName: 'GPT-6.3-Astra', isDefault: true },
    { engine: 'codex', id: 'gpt-6.1-terra', displayName: 'GPT-6.1 Terra', isDefault: false },
  ])
  assert.equal(modelLabels(rows[0]).full, 'GPT-6.3-Astra')
  assert.deepEqual(offeredPickerRows('codex', [], ''), [])
  const source = readFileSync(new URL('../../components/sessions/useSideChatPicker.ts', import.meta.url), 'utf8')
  assert.match(source, /offeredPickerRows\(engine\.value, offered\.value,/)
  assert.doesNotMatch(source, /description: o\.description/)
})

test('picker rail: every engine with an eligible model, started or not', () => {
  assert.deepEqual(sessionPickerEngines(draft, accounts, both), ['claude', 'codex'])
  // A started session still lists the other engine: the picker shows it disabled.
  assert.deepEqual(sessionPickerEngines({ ...draft, engine: 'claude', started_at: 't' }, accounts, both), ['claude', 'codex'])
  assert.deepEqual(sessionPickerEngines(draft, accounts, menuCatalog({ 'claude:project-claude': [large] })), ['claude'])
  assert.deepEqual(sessionPickerEngines(draft, accounts, menuCatalog({})), [])
  // The run's own account wins over the default one.
  const own = menuCatalog({ 'claude:project-claude': [large], 'codex:mine': [sol] })
  assert.deepEqual(sessionPickerEngines(draft, accounts, own), ['claude'])
  assert.deepEqual(sessionPickerEngines({ ...draft, codex_account_id: 'mine' }, accounts, own), ['claude', 'codex'])
})

test('picker rail before the first start: an engine another ready account can serve', () => {
  const lists = menuCatalog({ 'claude:beo': [small], 'codex:codex-login': [sol] })
  const managed = (status) => ({ claude: [{ id: 'beo', status }, { id: 'project-claude', status: 'needs_login' }], codex: [] })
  assert.deepEqual(sessionPickerEngines(draft, accounts, lists, managed('ready')), ['claude', 'codex'])
  // Only a ready account counts, and only one with eligible models.
  assert.deepEqual(sessionPickerEngines(draft, accounts, lists, managed('needs_login')), ['codex'])
  const noList = menuCatalog({ 'codex:codex-login': [sol] })
  assert.deepEqual(sessionPickerEngines(draft, accounts, noList, managed('ready')), ['codex'])
  // No managed account (native login) or a store not loaded yet: as before.
  for (const none of [{}, { claude: [], codex: [] }]) {
    assert.deepEqual(sessionPickerEngines(draft, accounts, lists, none), sessionPickerEngines(draft, accounts, lists))
  }
  // The session's own account serving the engine too lists it once.
  const own = menuCatalog({ 'claude:project-claude': [large], 'claude:beo': [small], 'codex:codex-login': [sol] })
  const alsoOwn = { claude: [{ id: 'beo', status: 'ready' }, { id: 'project-claude', status: 'ready' }] }
  assert.deepEqual(sessionPickerEngines(draft, accounts, own, alsoOwn), ['claude', 'codex'])
  // A started session keeps its own account's engines, as before.
  for (const started of [{ session_id: 's' }, { started_at: 't' }, { status: 'running' }]) {
    assert.deepEqual(sessionPickerEngines({ ...draft, ...started }, accounts, lists, managed('ready')), ['codex'])
  }
})

test('pinning another account gives the session its default model', () => {
  const lists = menuCatalog({ 'claude:beo': [small, large] })
  const defaults = { claude: 'sora', codex: null }
  const mirror = { ...draft, engine: 'claude', session_id: 's', model: null }
  // Before the pin the default account lists nothing: no model, cannot send.
  assert.deepEqual(sessionSelection(mirror, {}, 'claude', defaults, lists),
    { runId: 'draft', projectId: 'p', engine: 'claude', accountId: 'sora', model: '', locked: true, ready: false })
  assert.deepEqual(sessionSelection({ ...mirror, claude_account_id: 'beo' }, {}, 'claude', defaults, lists),
    { runId: 'draft', projectId: 'p', engine: 'claude', accountId: 'beo', model: small, locked: true, ready: true })
  assert.deepEqual(sessionSelection({ ...draft, claude_account_id: 'beo' }, {}, 'claude', defaults, lists),
    { runId: 'draft', projectId: 'p', engine: 'claude', accountId: 'beo', model: small, locked: false, ready: true })
})
