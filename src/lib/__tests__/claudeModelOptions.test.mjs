import { test } from 'node:test'
import assert from 'node:assert/strict'
import { effectiveModelOptions, combinedModelOptions, filterEnabledOptions } from '../engineOptions.ts'

const values = (opts) => opts.map((o) => o.value)
const rows = (...ids) => ids.map(value => ({ value, label: 'Same name' }))

test('empty discovery never offers a curated ID or default placeholder', () => {
  for (const engine of ['claude', 'codex', 'other']) {
    assert.deepEqual(effectiveModelOptions(engine, { codex: [] }), [])
  }
  assert.deepEqual(combinedModelOptions({ claude: [], codex: [], defaultLabel: 'Default' }), [])
})

test('a full ID is authoritative including dates and discovered context variants', () => {
  const ids = ['claude-opus-5-5[1m]', 'claude-opus-5-5', 'claude-haiku-4-5-20251001']
  const opts = effectiveModelOptions('claude', { claude: rows(...ids, ids[1]), codex: [] })
  assert.deepEqual(values(opts), ids)
  assert.equal(opts[0].label, ids[0])
  assert.deepEqual(values(filterEnabledOptions(opts, { claude: [ids[0]] }, 'claude', ids[1])), [ids[0]])
})

test('only offered groups appear, preserving distinct IDs even with the same display name', () => {
  const codex = effectiveModelOptions('codex', { codex: rows('new', 'other') })
  const options = combinedModelOptions({ claude: [], codex, codexLabel: 'Codex' })
  assert.deepEqual(values(options), ['__group:codex', 'new', 'other'])
  assert.ok(options[0].header)
  assert.notEqual(options[1].label, options[2].label)
})
