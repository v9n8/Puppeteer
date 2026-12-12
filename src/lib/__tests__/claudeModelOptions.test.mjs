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
