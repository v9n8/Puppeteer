// Unit tests for lib/autoBalance.ts: the Claude / Codex auto-balance blocks of
// Settings → Accounts (AU-25).
// Run: node --test src/lib/__tests__/autoBalance.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { balanceSuggestion, isAutoBalanceOn, showsAutoBalance } from '../autoBalance.ts'

const accounts = [{ id: 'c1', label: 'Work' }, { id: 'c2', label: 'Home' }]
const verdict = (extra = {}) => ({ should_swap: true, recommended_id: 'c2', current_default_id: 'c1', ...extra })

test('the block shows from two managed accounts on', () => {
  assert.equal(showsAutoBalance(0), false)
  assert.equal(showsAutoBalance(1), false)
  assert.equal(showsAutoBalance(2), true)
  assert.equal(showsAutoBalance(5), true)
})

test('the toggle is on unless saved as "false"', () => {
  assert.equal(isAutoBalanceOn('true'), true)
  assert.equal(isAutoBalanceOn('false'), false)
  assert.equal(isAutoBalanceOn(undefined), false)
})

test('the suggestion names the recommended account only when a swap is due', () => {
  assert.equal(balanceSuggestion(verdict(), accounts), 'Home')
  assert.equal(balanceSuggestion(verdict({ should_swap: false }), accounts), null)
  assert.equal(balanceSuggestion(verdict({ recommended_id: 'c1' }), accounts), null)
  assert.equal(balanceSuggestion(verdict({ recommended_id: null }), accounts), null)
  assert.equal(balanceSuggestion(null, accounts), null)
  // No managed default yet (shared login): adopting one is a suggestion too.
  assert.equal(balanceSuggestion(verdict({ current_default_id: null }), accounts), 'Home')
})

test('the Codex block mirrors the Claude one on its own keys and store', () => {
  const vue = readFileSync(new URL('../../components/settings/EngineAccountsCard.vue', import.meta.url), 'utf8')
  assert.match(vue, /v-if="showsAutoBalance\(claudeStore\.accounts\.length\)"/)
  assert.match(vue, /v-if="showsAutoBalance\(codexStore\.accounts\.length\)"/)
  assert.match(vue, /settings\.codex_auto_balance = codexBalanceOn \? 'false' : 'true'/)
  assert.match(vue, /v-model="settings\.codex_auto_balance_min_swap_minutes"/)
  assert.match(vue, /v-model="settings\.codex_auto_balance_swap_threshold_pct"/)
  assert.match(vue, /v-if="settings\.codex_auto_balance === 'false'" #actions/)
  assert.match(vue, /codexStore\.setDefault\(id\)/)
  const store = readFileSync(new URL('../../stores/codexAccounts.ts', import.meta.url), 'utf8')
  assert.match(store, /invoke<BalanceRecommendation>\('get_codex_balance'\)/)
})
