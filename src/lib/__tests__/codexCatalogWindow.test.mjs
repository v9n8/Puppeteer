import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseStreamPayload } from '../../controller/protocol.ts'
import { codexCatalogWindow } from '../codexCatalogWindow.ts'
import { eligibleOptions } from '../modelCatalog.ts'

const sol = 'gpt-6.2-sol'
const astra = 'gpt-6.2-astra'
const row = (value, fields = {}) => ({ value, label: value, ...fields })
const source = (account_id, models, engine = 'codex') => ({ engine, account_id, models })
const scanned = (account_key, models, refreshed_at = 't') => ({
  account_key, account_label: account_key, source: 'codex debug models', lifetime: 'fixture', refreshed_at, models,
})
const desktop = (byAccount) => ({ byAccount: { codex: byAccount, claude: {} }, activeKey: { codex: 'a1', claude: 'default' }, validation: {} })

test('desktop uses the exact model from the specified verified account', () => {
  const catalog = desktop({
    a1: scanned('a1', [row(sol, { context_window: 600_000 })]),
    a2: scanned('a2', [row(sol, { context_window: 500_000 }), row(astra, { context_window: 272_000 })]),
    pending: scanned('pending', [row(sol, { context_window: 500_000 })], null),
    default: scanned('default', [row(sol, { context_window: 500_000 })]),
  })
  assert.equal(codexCatalogWindow(catalog, 'a2', sol), 500_000)
  assert.equal(codexCatalogWindow(catalog, 'a2', astra), 272_000)
  assert.equal(codexCatalogWindow(catalog, 'a1', astra), null)
  for (const account of ['missing', 'pending', 'default', '', ' ', null, undefined]) {
    assert.equal(codexCatalogWindow(catalog, account, sol), null)
  }
  for (const model of ['gpt-6.2', 'GPT-6.2-SOL', ' gpt-6.2-sol', 'default', '', null, undefined]) {
    assert.equal(codexCatalogWindow(catalog, 'a2', model), null)
  }
  assert.equal(codexCatalogWindow(null, 'a2', sol), null)
})

test('legacy desktop rows are selectable and lookup follows a refreshed snapshot', () => {
  const legacy = desktop({ a1: scanned('a1', [row(sol)]), a2: scanned('a2', [row(sol)]) })
  assert.deepEqual(eligibleOptions(legacy, 'codex', 'a2', null), [row(sol)])
  assert.equal(codexCatalogWindow(legacy, 'a2', sol), null)

  const refreshed = desktop({
    ...legacy.byAccount.codex,
    a2: scanned('a2', [row(sol, { context_window: 500_000 })]),
  })
  assert.equal(codexCatalogWindow(refreshed, 'a2', sol), 500_000)
  assert.equal(codexCatalogWindow(refreshed, 'a1', sol), null)
  assert.equal(codexCatalogWindow(legacy, 'a2', sol), null)
})

test('Controller uses run-account sources while the active rows retain their own metadata', () => {
  const active = row(sol, { context_window: 600_000, description: 'Fixture Sol' })
  const other = row(sol, { context_window: 500_000 })
  const payload = parseStreamPayload({
    kind: 'engine_model_options',
    engines: [],
    codex_models: [active],
    model_sources: [
      source('a1', [active]),
      source('a2', [row(sol, { context_window: 900_000 })], 'claude'),
      source('a2', [other, row(astra, { context_window: 272_000 })]),
      source(null, [other]),
      source('default', [other]),
    ],
  })
  assert.deepEqual(payload.codex_models, [active])
  assert.equal(codexCatalogWindow(payload.model_sources, 'a2', sol), 500_000)
  assert.equal(codexCatalogWindow(payload.model_sources, 'a2', astra), 272_000)
  assert.equal(codexCatalogWindow(payload.model_sources, 'a1', astra), null)
  for (const account of [null, 'default', '', 'missing']) {
    assert.equal(codexCatalogWindow(payload.model_sources, account, sol), null)
  }
})

test('missing or invalid windows leave model rows intact on both Controller lists', () => {
  const invalid = [0, -1, 1.5, '500000', 2 ** 53, Infinity, NaN, {}, null, undefined]
  const models = invalid.map((context_window, index) => row(`fixture-model-${index}`, { context_window }))
  const otherMetadata = row(sol, { max_context_window: 872_000, effective_context_window_percent: 95 })
  const supplied = [...models, otherMetadata]
  const expected = supplied.map(({ value }) => row(value))
  const payload = parseStreamPayload({
    kind: 'engine_model_options',
    engines: [],
    codex_models: supplied,
    model_sources: [source('a1', supplied)],
  })
  const local = desktop({ a1: scanned('a1', supplied) })
  assert.deepEqual(payload.codex_models, expected)
  assert.deepEqual(payload.model_sources[0].models, expected)
  for (const { value } of expected) {
    assert.equal(codexCatalogWindow(local, 'a1', value), null)
    assert.equal(codexCatalogWindow(payload.model_sources, 'a1', value), null)
  }
  const old = parseStreamPayload({ kind: 'engine_model_options', engines: [], codex_models: [row(sol)] })
  assert.deepEqual(old.codex_models, [row(sol)])
  assert.equal(codexCatalogWindow(old.model_sources, 'a1', sol), null)
})
