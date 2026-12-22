// Unit tests for formatTokensShort in lib/contextLimits.ts (V3-16 AC-3: "82k/200k", not "82.0k/200.0k").
// Run: node --test src/lib/__tests__/contextLimits.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { formatTokensShort, resolveContextLimit } from '../contextLimits.ts'

test('round thousands drop the ".0"', () => {
  assert.equal(formatTokensShort(82_000), '82k')
  assert.equal(formatTokensShort(200_000), '200k')
  assert.equal(formatTokensShort(41_000), '41k')
})

test('fractions keep one decimal', () => {
  assert.equal(formatTokensShort(45_200), '45.2k')
  assert.equal(formatTokensShort(1_500_000), '1.5M')
})

test('round millions and small counts', () => {
  assert.equal(formatTokensShort(1_000_000), '1M')
  assert.equal(formatTokensShort(999), '999')
})

// A CLI-synced log carries no reported window: the name rule must not say 200k for a
// claude-opus-5-5 run the CLI auto-compacted at 374k.
test('Opus / Sonnet 5+ estimate 400k, older Claude 200k, [1m] 1M', () => {
  for (const m of ['claude-opus-5-5', 'claude-sonnet-5-5', 'claude-opus-6-0', 'us.anthropic.claude-opus-5-5-v1:0']) {
    assert.equal(resolveContextLimit(m), 400_000, m)
  }
  for (const m of [
    'claude-sonnet-4-6', 'claude-opus-4-8', 'claude-haiku-4-5', 'claude-haiku-5-5',
    // Old-style ids end in a date, not a major version.
    'claude-3-5-sonnet-20241022', 'claude-3-7-sonnet-20250219', 'claude-3-opus-20240229',
    'anthropic.claude-3-5-sonnet-20240620-v1:0',
  ]) assert.equal(resolveContextLimit(m), 200_000, m)
  assert.equal(resolveContextLimit('claude-opus-5-5[1m]'), 1_000_000)
  assert.equal(resolveContextLimit('claude-opus-5-5', 300_000), 300_000)
})

// Before the first init the Controller bar only has the composer pick, which may be a CLI alias.
test('CLI aliases for an Opus / Sonnet 5 estimate 400k; haiku and [1m] keep theirs', () => {
  for (const m of ['opus', 'Sonnet', 'opusplan', 'default', 'best', ' opus ']) assert.equal(resolveContextLimit(m), 400_000, m)
  assert.equal(resolveContextLimit('haiku'), 200_000)
  for (const m of ['opus[1m]', 'sonnet[1m]', 'fable']) assert.equal(resolveContextLimit(m), 1_000_000, m)
})
