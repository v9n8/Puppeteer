// Unit tests for lib/enabledModels.ts (models that are on, V3-62).
// Run: node --test src/lib/__tests__/enabledModels.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  parseEnabledModels, modelBlockedError, ALL_MODELS_ON,
  isModelOff, modelBlocks, projectModelRows, draftOn, engineListToSave, draftSummary,
  intersectEnabled, firstEnabled, parseProjectEnabledModels, parseModelLists,
} from '../enabledModels.ts'
import { filterEnabledOptions } from '../engineOptions.ts'
import { otherScannedIds } from '../modelCatalog.ts'

test('unset, broken or null means every model is on', () => {
  for (const raw of [undefined, null, '', 'not json', '[]', '{}', '{"claude":null,"codex":null}', 42, ['x']]) {
    assert.deepEqual(parseEnabledModels(raw), ALL_MODELS_ON, String(raw))
  }
})

test('lists are trimmed, deduplicated and keep their order', () => {
  assert.deepEqual(
    parseEnabledModels('{"claude":[" claude-sonnet-4-6 ","",3,"claude-sonnet-4-6","claude-haiku-4-5"],"codex":"x"}'),
    { claude: ['claude-sonnet-4-6', 'claude-haiku-4-5'], codex: null },
  )
  // An empty list is kept: only "Default (engine picks)" is left.
  assert.deepEqual(parseEnabledModels('{"codex":[]}'), { claude: null, codex: [] })
})

test('a phone frame carries the object itself', () => {
  assert.deepEqual(parseEnabledModels({ claude: ['claude-opus-4-8'], codex: null }), {
    claude: ['claude-opus-4-8'],
    codex: null,
  })
})

test('the backend refusal codes are recognized with their model', () => {
  assert.deepEqual(
    modelBlockedError('model_disabled:claude-opus-4-8: Model claude-opus-4-8 is turned off in Settings › Model.'),
    { code: 'modelDisabled', model: 'claude-opus-4-8' },
  )
  assert.deepEqual(
    modelBlockedError(new Error('model_default_disabled:claude-opus-4-8[1m]: Model … is the default model')),
    { code: 'modelDefaultDisabled', model: 'claude-opus-4-8[1m]' },
  )
  for (const other of ['Run is already active', 'budget: over', 'model_disabled', 'x model_disabled:a: b']) {
    assert.equal(modelBlockedError(other), null, other)
  }
})

// Settings › Model (V3-63) ------------------------------------------------------

const rows = (...ids) => ids.map((value) => ({ value, label: value }))
const MODEL_OPTIONS = {
  claude: rows('', 'claude-opus-4-8', 'claude-sonnet-4-6', 'claude-haiku-4-5'),
  codex: rows('', 'gpt-5.5'),
}
const ON = { claude: ['claude-sonnet-4-6', 'claude-haiku-4-5'], codex: ['gpt-5.5'] }

test('isModelOff: default, aliases and null lists are never off', () => {
  assert.equal(isModelOff('claude', '', ON), false)
  assert.equal(isModelOff('claude', 'sonnet', ON), false)
  assert.equal(isModelOff('claude', 'claude-opus-4-8', null), false)
  assert.equal(isModelOff('claude', 'claude-opus-4-8', { claude: null, codex: [] }), false)
  assert.equal(isModelOff('claude', 'claude-opus-4-8', ON), true)
  assert.equal(isModelOff('codex', 'gpt-5.4', ON), true)
  // A fallback list is off when any of its ids is.
  assert.equal(isModelOff('claude', 'claude-sonnet-4-6, claude-haiku-4-5', ON), false)
  assert.equal(isModelOff('claude', 'claude-sonnet-4-6, claude-opus-4-8', ON), true)
})

test('filterEnabledOptions: null keeps everything', () => {
  assert.deepEqual(filterEnabledOptions(MODEL_OPTIONS.claude, null, 'claude', ''), MODEL_OPTIONS.claude)
  assert.deepEqual(filterEnabledOptions(MODEL_OPTIONS.codex, ALL_MODELS_ON, 'codex', ''), MODEL_OPTIONS.codex)
})

test('filterEnabledOptions: keeps Default, the alias and the models that are on', () => {
  const opts = [{ value: '', label: 'Off' }, { value: 'sonnet', label: 'sonnet' }, ...MODEL_OPTIONS.claude.slice(1)]
  assert.deepEqual(
    filterEnabledOptions(opts, ON, 'claude', '').map((o) => o.value),
    ['', 'sonnet', 'claude-sonnet-4-6', 'claude-haiku-4-5'],
  )
})

test('filterEnabledOptions: an empty list leaves only Default', () => {
  assert.deepEqual(
    filterEnabledOptions(MODEL_OPTIONS.codex, { claude: null, codex: [] }, 'codex', '').map((o) => o.value),
    [''],
  )
})

test('filterEnabledOptions: a stored disabled id disappears', () => {
  const out = filterEnabledOptions(MODEL_OPTIONS.claude, ON, 'claude', 'claude-opus-4-8')
  assert.deepEqual(out.map((o) => o.value), ['', 'claude-sonnet-4-6', 'claude-haiku-4-5'])
  assert.equal(filterEnabledOptions(MODEL_OPTIONS.claude, ON, 'claude', 'gpt-5.4').length, 3)
})

const IDS = ['a', 'b', 'c', 'd']

test('modelBlocks: models that are on are available, the others turned off, in list order', () => {
  const blocks = modelBlocks(IDS, ['a', 'b', 'c'])
  assert.deepEqual(Object.keys(blocks), ['available', 'off'])
  assert.deepEqual(blocks.available, [{ id: 'a', on: true }, { id: 'b', on: true }, { id: 'c', on: true }])
  assert.deepEqual(blocks.off, [{ id: 'd', on: false }])
  // The tab count ("Claude 4/4"): null = all on.
  assert.equal(modelBlocks(IDS, null).available.length, 4)
})

test('a project lists the models off app-wide as locked', () => {
  const rows = projectModelRows(IDS, ['a', 'b', 'c'])
  assert.deepEqual(rows, [{ id: 'a', locked: false }, { id: 'b', locked: false }, { id: 'c', locked: false }, { id: 'd', locked: true }])
  assert.deepEqual(projectModelRows(IDS, null).filter((r) => r.locked), [])
})

test('draftOn flips the saved state of a changed row', () => {
  assert.equal(draftOn(['a'], new Set(), 'a'), true)
  assert.equal(draftOn(['a'], new Set(['a']), 'a'), false)
  assert.equal(draftOn(['a'], new Set(['b']), 'b'), true)
  assert.equal(draftOn(null, new Set(['b']), 'b'), false)
})

test('engineListToSave: nothing changed keeps the saved value, else display order', () => {
  assert.equal(engineListToSave(IDS, null, new Set()), null)
  assert.deepEqual(engineListToSave(IDS, null, new Set(['b'])), ['a', 'c', 'd'])
  assert.deepEqual(engineListToSave(IDS, ['d', 'a'], new Set(['b'])), ['a', 'b', 'd'])
  // A saved id no longer listed is kept at the end.
  assert.deepEqual(engineListToSave(IDS, ['gone', 'a'], new Set(['a'])), ['gone'])
  assert.deepEqual(engineListToSave(IDS, ['a'], new Set(['a'])), [])
})

test('engineListToSave keeps a locked model the project has on, so it comes back with the app switch', () => {
  // Project follows "all on"; x is off app-wide (locked); the user switches b off.
  assert.deepEqual(engineListToSave(['a', 'b', 'c'], null, new Set(['b']), ['x']), ['a', 'c', 'x'])
  // An explicit list keeps x where it is on, and not where it is off.
  assert.deepEqual(engineListToSave(['a', 'b', 'c'], ['a', 'b', 'x'], new Set(['b']), ['x']), ['a', 'x'])
  assert.deepEqual(engineListToSave(['a', 'b', 'c'], ['a', 'b'], new Set(['b']), ['x']), ['a'])
})

// A list saved from one account's view keeps the models only another scanned account lists.
const scan = (...ids) => ({ refreshed_at: '2027-01-01T00:00:00Z', models: ids.map((value) => ({ value, label: value })) })
const CATALOG = {
  byAccount: { claude: { b: scan('claude-b1', 'claude-x'), a: scan('claude-b1', 'claude-a-only') }, codex: { x1: scan('gpt-a') } },
  activeKey: { claude: 'b', codex: 'x1' },
}
const SHOWN_B = ['claude-b1', 'claude-x']

test('engineListToSave keeps another account\'s model as the saved list has it', () => {
  const other = otherScannedIds(CATALOG, 'claude', SHOWN_B)
  // "All on": switching x off on B's list leaves A's model on.
  const saved = engineListToSave(SHOWN_B, null, new Set(['claude-x']), other)
  assert.deepEqual(saved, ['claude-b1', 'claude-a-only'])
  assert.equal(isModelOff('claude', 'claude-a-only', { claude: saved, codex: null }), false)
  // A concrete list without it keeps it off; one with it keeps it on.
  assert.deepEqual(engineListToSave(SHOWN_B, ['claude-b1', 'claude-x'], new Set(['claude-x']), other), ['claude-b1'])
  assert.deepEqual(engineListToSave(SHOWN_B, ['claude-a-only', 'claude-b1', 'claude-x'], new Set(['claude-x']), other), ['claude-b1', 'claude-a-only'])
})

test('engineListToSave with other accounts\' ids: nothing flipped keeps the saved value', () => {
  assert.equal(engineListToSave(SHOWN_B, null, new Set(), ['claude-a-only']), null)
  const list = ['claude-b1']
  assert.equal(engineListToSave(SHOWN_B, list, new Set(), ['claude-a-only']), list)
})

test('one scanned account: nothing else to keep, the save is as before', () => {
  const one = { ...CATALOG, byAccount: { ...CATALOG.byAccount, claude: { b: CATALOG.byAccount.claude.b } } }
  assert.deepEqual(otherScannedIds(one, 'claude', SHOWN_B), [])
  assert.deepEqual(otherScannedIds(CATALOG, 'codex', ['gpt-a']), [])
  for (const [list, flips] of [[null, ['claude-x']], [['claude-b1'], ['claude-b1']], [['gone', 'claude-x'], ['claude-b1']]]) {
    assert.deepEqual(
      engineListToSave(SHOWN_B, list, new Set(flips), otherScannedIds(one, 'claude', SHOWN_B)),
      engineListToSave(SHOWN_B, list, new Set(flips)),
    )
  }
})

test('every shown model off while all are on: the other account\'s models stay, a moved default goes to the first', () => {
  const saved = engineListToSave(SHOWN_B, null, new Set(SHOWN_B), otherScannedIds(CATALOG, 'claude', SHOWN_B))
  assert.deepEqual(saved, ['claude-a-only'])
  assert.equal(firstEnabled('claude', { claude: saved, codex: null }), 'claude-a-only')
})

test('Project › Model: a model off in Settings that another account lists is kept once', () => {
  // Rows: b1 switchable, x locked (off in Settings); A lists x too. The page excludes every
  // row (switchable and locked) from the other ids, so the two parts never overlap.
  const ids = ['claude-b1']
  const locked = ['claude-x']
  const unshown = [...locked, ...otherScannedIds(CATALOG, 'claude', [...ids, ...locked])]
  assert.deepEqual(unshown, ['claude-x', 'claude-a-only'])
  assert.deepEqual(engineListToSave(ids, null, new Set(['claude-b1']), unshown), ['claude-x', 'claude-a-only'])
  // Excluding only the switchable rows would list x twice.
  assert.deepEqual(otherScannedIds(CATALOG, 'claude', ids), ['claude-x', 'claude-a-only'])
})

// The default A needs a sign-in, so the page shows B's list (fallback). A has left the
// catalog; its last scan comes as known ids and keeps its saved state like another account's.
const FALLBACK = {
  byAccount: { claude: { b: scan('claude-shared', 'claude-b1') }, codex: {} },
  activeKey: { claude: 'a', codex: 'default' },
  known: { claude: { a: ['claude-a-only', 'claude-shared'] }, codex: {} },
}
const SHOWN_FALLBACK = ['claude-shared', 'claude-b1']

test('a signed-out account\'s last scan stays on when all models are on', () => {
  const saved = engineListToSave(SHOWN_FALLBACK, null, new Set(['claude-b1']), otherScannedIds(FALLBACK, 'claude', SHOWN_FALLBACK))
  assert.deepEqual(saved, ['claude-shared', 'claude-a-only'])
  assert.equal(isModelOff('claude', 'claude-a-only', { claude: saved, codex: null }), false)
})

test('a signed-out account\'s model off in a concrete list stays off', () => {
  const other = otherScannedIds(FALLBACK, 'claude', SHOWN_FALLBACK)
  const saved = engineListToSave(SHOWN_FALLBACK, ['claude-shared', 'claude-b1'], new Set(['claude-b1']), other)
  assert.deepEqual(saved, ['claude-shared'])
  assert.equal(saved.includes('claude-a-only'), false)
})

test('known ids change nothing when nothing is flipped', () => {
  const other = otherScannedIds(FALLBACK, 'claude', SHOWN_FALLBACK)
  assert.equal(engineListToSave(SHOWN_FALLBACK, null, new Set(), other), null)
  const list = ['claude-b1']
  assert.equal(engineListToSave(SHOWN_FALLBACK, list, new Set(), other), list)
})

test('a signed-out account that never completed a scan has nothing to keep: the save is as before', () => {
  const never = { ...FALLBACK, known: { claude: {}, codex: {} } }
  for (const [list, flips] of [[null, ['claude-b1']], [['claude-shared'], ['claude-b1']]]) {
    assert.deepEqual(
      engineListToSave(SHOWN_FALLBACK, list, new Set(flips), otherScannedIds(never, 'claude', SHOWN_FALLBACK)),
      engineListToSave(SHOWN_FALLBACK, list, new Set(flips)),
    )
  }
})

test('Project › Model keeps a signed-out account\'s model once, beside locked and other scanned ids', () => {
  // A's known ids overlap a locked row (shared) and another scanned account's list (c-only).
  const s = {
    ...FALLBACK,
    byAccount: { ...FALLBACK.byAccount, claude: { ...FALLBACK.byAccount.claude, c: scan('claude-c-only') } },
    known: { claude: { a: ['claude-a-only', 'claude-shared', 'claude-c-only'] }, codex: {} },
  }
  const ids = ['claude-b1']
  const locked = ['claude-shared']
  const unshown = [...locked, ...otherScannedIds(s, 'claude', [...ids, ...locked])]
  const saved = engineListToSave(ids, null, new Set(['claude-b1']), unshown)
  assert.deepEqual(saved, ['claude-shared', 'claude-c-only', 'claude-a-only'])
  assert.equal(new Set(saved).size, saved.length)
})

test('draftSummary lists what turns on and off', () => {
  assert.deepEqual(draftSummary(IDS, ['a', 'b'], new Set(['b', 'c'])), { on: ['c'], off: ['b'] })
})

// Project › Model (V3-64): the same cases as model_policy::project's Rust tests -----

test('intersectEnabled narrows the global list by the project\'s', () => {
  const global = { claude: ['claude-opus-5-5', 'claude-sonnet-4-6', 'claude-haiku-4-5'], codex: null }
  // Following Settings: the global list as is.
  assert.deepEqual(intersectEnabled(global, null), global)
  assert.deepEqual(intersectEnabled(global, undefined), global)
  // Only ids on in both, in the project's order; all on globally gives the project's list.
  const p = { claude: ['claude-haiku-4-5', 'claude-opus-4-8', 'claude-sonnet-4-6'], codex: ['gpt-5.5'] }
  assert.deepEqual(intersectEnabled(global, p), { claude: ['claude-haiku-4-5', 'claude-sonnet-4-6'], codex: ['gpt-5.5'] })
  // An engine the project leaves at null follows the global list.
  assert.deepEqual(intersectEnabled(global, { claude: null, codex: [] }), { claude: global.claude, codex: [] })
  // Every model off in the project: only the engine's own pick is left.
  const none = intersectEnabled(global, { claude: [], codex: [] })
  assert.equal(isModelOff('claude', 'claude-sonnet-4-6', none), true)
  assert.equal(isModelOff('claude', 'sonnet', none), false)
  assert.equal(firstEnabled('claude', none), '')
})

test('a model off in Settings is off in the project until it is back', () => {
  const p = { claude: ['claude-opus-5-5', 'claude-haiku-4-5'], codex: null }
  const off = intersectEnabled({ claude: ['claude-haiku-4-5'], codex: null }, p)
  assert.equal(isModelOff('claude', 'claude-opus-5-5', off), true)
  assert.equal(firstEnabled('claude', off), 'claude-haiku-4-5')
  const back = intersectEnabled(ALL_MODELS_ON, p)
  assert.equal(isModelOff('claude', 'claude-opus-5-5', back), false)
  assert.equal(firstEnabled('claude', back), 'claude-opus-5-5')
  // `null` (all on) has no first model: nothing moves.
  assert.equal(firstEnabled('codex', back), '')
})

test('a phone frame carries the project lists by project id', () => {
  assert.deepEqual(parseProjectEnabledModels(undefined), {})
  assert.deepEqual(parseProjectEnabledModels(['x']), {})
  assert.deepEqual(parseProjectEnabledModels({ p1: { claude: ['claude-haiku-4-5'], codex: null }, p2: 'broken' }), {
    p1: { claude: ['claude-haiku-4-5'], codex: null },
    p2: ALL_MODELS_ON,
  })
  // Both lists of the frame, each only when the Host sent it.
  assert.deepEqual(parseModelLists({ engines: [] }), {})
  assert.deepEqual(parseModelLists({ enabled_models: { codex: ['gpt-5.5'] }, project_enabled_models: { p1: {} } }), {
    enabled_models: { claude: null, codex: ['gpt-5.5'] },
    project_enabled_models: { p1: ALL_MODELS_ON },
  })
})

test('a refusal by the project\'s list names the project', () => {
  assert.deepEqual(
    modelBlockedError('model_disabled:claude-opus-4-8: Model claude-opus-4-8 is turned off for project "Client A" (Project › Model). Turn it on there or pick another model.'),
    { code: 'modelDisabled', model: 'claude-opus-4-8', project: 'Client A' },
  )
  assert.deepEqual(
    modelBlockedError('model_default_disabled:gpt-5.4: Model gpt-5.4 is the default model for new sessions but is turned off for project "x" (Project › Model). Change it.'),
    { code: 'modelDefaultDisabled', model: 'gpt-5.4', project: 'x' },
  )
})
