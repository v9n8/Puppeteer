// The catalog fields of a Host's engine_model_options frame (controller/modelSources.ts).
// Run: node --test src/lib/__tests__/controllerModelSources.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseFetchedModels, parseModelSources } from '../../controller/modelSources.ts'

test('an older Host sends none of the fields and none appear', () => {
  assert.deepEqual(parseModelSources({ engines: [] }), {})
})

test('sources, project overrides and the default engine are read; malformed parts dropped', () => {
  const out = parseModelSources({
    model_sources: [
      { engine: 'claude', account_id: 'a1', models: [{ value: 'claude-opus-5-5[1m]', label: 'Opus (1M)' }, { value: 3 }], default_model: 'claude-opus-5-5[1m]', reported_default: null },
      { engine: 'codex', account_id: null, models: [], default_model: null },
      { engine: 'other', models: [] },
      'junk',
    ],
    project_defaults: { p1: { engine: 'claude', model_claude: 'claude-opus-5-5[1m]', claude_account_id: 'a1' }, p2: 7 },
    default_engine: 'claude',
  })
  assert.deepEqual(out.model_sources.map((s) => [s.engine, s.account_id, s.models.map((m) => m.value)]), [
    ['claude', 'a1', ['claude-opus-5-5[1m]']],
    ['codex', null, []],
  ])
  assert.equal(out.model_sources[1].reported_default, null)
  assert.deepEqual(out.project_defaults, {
    p1: { engine: 'claude', model_claude: 'claude-opus-5-5[1m]', model_codex: null, claude_account_id: 'a1', codex_account_id: null },
  })
  assert.equal(out.default_engine, 'claude')
})

test('a row keeps the string entries of its effort levels; none left or absent stays absent', () => {
  const rows = [
    { value: 'gpt-x', label: 'gpt-x', effort_levels: ['low', 3, 'high'] },
    { value: 'gpt-y', label: 'gpt-y' },
    { value: 'gpt-z', label: 'gpt-z', effort_levels: [3] },
  ]
  const check = (models) => {
    assert.deepEqual(models[0].effort_levels, ['low', 'high'])
    assert.equal('effort_levels' in models[1], false)
    assert.equal('effort_levels' in models[2], false)
  }
  check(parseModelSources({ model_sources: [{ engine: 'codex', account_id: 'x1', models: rows }] }).model_sources[0].models)
  // The top-level codex_models / claude_models go through the same parser.
  check(parseFetchedModels(rows))
})
