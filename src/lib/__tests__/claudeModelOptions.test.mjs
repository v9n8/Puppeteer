// Unit tests for claudeOptions / effectiveModelOptions of lib/engineOptions.ts: the
// Claude models a scan discovers, merged with the curated table.
// Run: node --test src/lib/__tests__/claudeModelOptions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { MODEL_OPTIONS, claudeOptions, effectiveModelOptions, filterEnabledOptions } from '../engineOptions.ts'

// What `discover_claude_models` cached for a real account (2026-12-10): pinned ids, CLI order.
const SCANNED = [
  ['claude-opus-5-5', 'Opus 5.5'],
  ['claude-fable-5-2', 'Fable 5.2'],
  ['claude-sonnet-5-5', 'Sonnet 5.5'],
  ['claude-haiku-5-5', 'Haiku 5.5'],
  ['claude-fable-5-1', 'Fable 5.1'],
  ['claude-haiku-4-5-20251001', 'Haiku 4.5'],
  ['claude-sonnet-5', 'Sonnet 5'],
  ['claude-opus-5', 'Opus 5'],
  ['claude-fable-5', 'Fable 5'],
  ['claude-opus-4-8', 'Opus 4.8'],
  ['claude-opus-4-7', 'Opus 4.7'],
  ['claude-opus-4-6', 'Opus 4.6'],
  ['claude-sonnet-4-6', 'Sonnet 4.6'],
].map(([value, label]) => ({ value, label }))

const curated = (id) => MODEL_OPTIONS.claude.find((o) => o.value === id)
const values = (opts) => opts.map((o) => o.value)

test('nothing discovered is exactly the curated table', () => {
  assert.equal(claudeOptions(MODEL_OPTIONS.claude, []), MODEL_OPTIONS.claude)
  assert.deepEqual(effectiveModelOptions('claude', { claude: [], codex: [] }), MODEL_OPTIONS.claude)
})

test('a real scan: CLI order, curated rows and their [1m] rows in place, curated leftovers last', () => {
  const opts = claudeOptions(MODEL_OPTIONS.claude, SCANNED)
  assert.deepEqual(values(opts), [
    '',
    'claude-opus-5-5',
    'claude-opus-5-5[1m]',
    'claude-fable-5-2',
    'claude-sonnet-5-5',
    'claude-haiku-5-5',
    'claude-fable-5-1',
    'claude-haiku-4-5',
    'claude-sonnet-5',
    'claude-opus-5',
    'claude-fable-5',
    'claude-opus-4-8',
    'claude-opus-4-8[1m]',
    'claude-opus-4-7',
    'claude-opus-4-6',
    'claude-sonnet-4-6',
    'claude-sonnet-4-6[1m]',
  ])
  assert.equal(new Set(values(opts)).size, opts.length)
  // Curated rows keep their own wording; a discovered-only row is named by its id.
  assert.equal(opts[1], curated('claude-opus-5-5'))
  assert.deepEqual(opts.find((o) => o.value === 'claude-sonnet-5-5'), {
    value: 'claude-sonnet-5-5', label: 'claude-sonnet-5-5', description: 'Sonnet 5.5',
  })
  // No [1m] row is made up for a discovered model.
  assert.ok(!values(opts).includes('claude-sonnet-5-5[1m]'))
})

test('a dated id becomes its curated row only when the undated form is curated', () => {
  const opts = claudeOptions(MODEL_OPTIONS.claude, [
    { value: 'claude-haiku-4-5-20251001', label: 'Haiku 4.5' },
    { value: 'claude-haiku-4-5', label: 'Haiku 4.5' },
    { value: 'claude-sonnet-9-20300101', label: 'Sonnet 9' },
  ])
  assert.equal(values(opts).filter((v) => v.startsWith('claude-haiku-4-5')).length, 1)
  assert.equal(opts[1], curated('claude-haiku-4-5'))
  assert.equal(opts[2].value, 'claude-sonnet-9-20300101')
})

test('curated ids the CLI no longer lists stay, at the end in curated order', () => {
  const opts = claudeOptions(MODEL_OPTIONS.claude, [{ value: 'claude-new-1', label: 'claude-new-1' }])
  // Same label as the id: no second line.
  assert.deepEqual(opts[1], { value: 'claude-new-1', label: 'claude-new-1' })
  assert.deepEqual(opts.slice(2), MODEL_OPTIONS.claude.slice(1))
})

test('the remote composer merges the host\'s Claude list; an older host sends none', () => {
  const opts = effectiveModelOptions('claude', { claude: SCANNED, codex: [] })
  assert.ok(values(opts).includes('claude-sonnet-5-5'))
  assert.deepEqual(effectiveModelOptions('claude', { codex: [] }), MODEL_OPTIONS.claude)
})

test('a discovered model is off under a saved list, on when nothing was ever saved', () => {
  const opts = claudeOptions(MODEL_OPTIONS.claude, SCANNED)
  const saved = { claude: ['claude-opus-5-5'], codex: null }
  assert.ok(!values(filterEnabledOptions(opts, saved, 'claude')).includes('claude-sonnet-5-5'))
  assert.ok(values(filterEnabledOptions(opts, { claude: null, codex: null }, 'claude')).includes('claude-sonnet-5-5'))
})
