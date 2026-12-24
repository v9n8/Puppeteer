import { test } from 'node:test'
import assert from 'node:assert/strict'
import { discoveredOptions, filterEnabledOptions } from '../engineOptions.ts'

const values = (opts) => opts.map((o) => o.value)
const rows = (...ids) => ids.map(value => ({ value, label: 'Same name' }))

test('empty discovery never offers a curated ID or default placeholder', () => {
  assert.deepEqual(discoveredOptions([]), [])
  assert.deepEqual(discoveredOptions(rows('default', '')), [])
})

test('a full ID is authoritative including dates and discovered context variants', () => {
  const ids = ['claude-opus-5-5[1m]', 'claude-opus-5-5', 'claude-haiku-4-5-20251001']
  const opts = discoveredOptions(rows(...ids, ids[1]))
  assert.deepEqual(values(opts), ids)
  assert.equal(opts[0].label, ids[0])
  assert.deepEqual(values(filterEnabledOptions(opts, { claude: [ids[0]] }, 'claude', ids[1])), [ids[0]])
})

test('discovery preserves distinct IDs with the same display name', () => {
  const options = discoveredOptions(rows('new', 'other'))
  assert.deepEqual(values(options), ['new', 'other'])
  assert.notEqual(options[0].label, options[1].label)
})

// The picker names a model by the catalog's display name, carried beside the
// ID label and the description, which other screens show unchanged.
const astra = { value: 'gpt-6.3-astra', label: 'GPT-6.3-Astra', description: 'Our most capable and intuitive model.' }

test('a Codex display name travels as its own field; label and description stay as they are', () => {
  assert.deepEqual(discoveredOptions([astra]), [
    { value: 'gpt-6.3-astra', label: 'gpt-6.3-astra', description: 'Our most capable and intuitive model.', displayName: 'GPT-6.3-Astra' },
  ])
})

test('a Claude display name stays the description and is also the display name', () => {
  assert.deepEqual(discoveredOptions([{ value: 'claude-opus-5-5[1m]', label: 'Opus 5.5 (1M)' }]), [
    { value: 'claude-opus-5-5[1m]', label: 'claude-opus-5-5[1m]', description: 'Opus 5.5 (1M)', displayName: 'Opus 5.5 (1M)' },
  ])
})

test('no display name when the label is the ID or blank', () => {
  const opts = discoveredOptions([
    { value: 'gpt-6.2-sol', label: 'gpt-6.2-sol', description: 'Fast and cheap' },
    { value: 'claude-x', label: 'claude-x' },
    { value: 'claude-y', label: '  ' },
  ])
  assert.equal(opts.length, 3)
  for (const o of opts) assert.equal('displayName' in o, false, o.value)
})
