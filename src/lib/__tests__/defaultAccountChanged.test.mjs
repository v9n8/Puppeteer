// Unit tests for lib/defaultAccountChanged.ts (toast after a deleted default account).
// Run: node --test src/lib/__tests__/defaultAccountChanged.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { defaultChangedMessage, parseDefaultChanged } from '../defaultAccountChanged.ts'

test('parseDefaultChanged: reads the backend payload', () => {
  assert.deepEqual(parseDefaultChanged({ engine: 'codex', from_label: 'A', to_label: 'C', to_status: 'ready' }), {
    engine: 'codex',
    fromLabel: 'A',
    toLabel: 'C',
    toStatus: 'ready',
  })
  assert.deepEqual(parseDefaultChanged({ engine: 'claude', from_label: 'A', to_label: null, to_status: null }), {
    engine: 'claude',
    fromLabel: 'A',
    toLabel: null,
    toStatus: null,
  })
})

test('parseDefaultChanged: anything else is not one', () => {
  assert.equal(parseDefaultChanged(null), null)
  assert.equal(parseDefaultChanged('x'), null)
  assert.equal(parseDefaultChanged({ engine: 'github', from_label: 'A', to_label: 'B', to_status: 'ready' }), null)
  assert.equal(parseDefaultChanged({ engine: 'claude', to_label: 'B', to_status: 'ready' }), null)
  assert.equal(parseDefaultChanged({ engine: 'claude', from_label: 'A', to_label: '', to_status: 'ready' }), null)
})

test('defaultChangedMessage: ready, needs a sign-in, or none left', () => {
  const base = { engine: 'claude', fromLabel: 'A' }
  assert.deepEqual(defaultChangedMessage({ ...base, toLabel: 'C', toStatus: 'ready' }), {
    key: 'defaultAccount.now',
    params: { engine: 'Claude', label: 'C' },
  })
  for (const status of ['needs_login', 'unknown', 'error']) {
    assert.equal(defaultChangedMessage({ ...base, toLabel: 'B', toStatus: status }).key, 'defaultAccount.nowNeedsLogin')
  }
  assert.deepEqual(defaultChangedMessage({ ...base, engine: 'codex', toLabel: null, toStatus: null }), {
    key: 'defaultAccount.none',
    params: { engine: 'Codex' },
  })
})
