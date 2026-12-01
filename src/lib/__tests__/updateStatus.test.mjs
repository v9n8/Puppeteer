// Unit tests for lib/updateStatus.ts (the Settings › About "Updates" card).
// Run: node --test src/lib/__tests__/updateStatus.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { updateLine, updateStatusFrom } from '../updateStatus.ts'

const t = (key, params = {}) => `${key}${Object.keys(params).length ? JSON.stringify(params) : ''}`
const fmt = (ms) => `@${ms}`
const base = { enabled: true, installing: false, lastCheckedAt: null, status: 'idle', version: null, error: null }
const line = (over) => updateLine({ ...base, ...over }, t, fmt)

test('updateStatusFrom: each answer of check_update, and a thrown error', () => {
  assert.deepEqual(updateStatusFrom({ status: 'up_to_date' }), { status: 'up_to_date', version: null, error: null })
  assert.deepEqual(updateStatusFrom({ status: 'unsupported' }), { status: 'unsupported', version: null, error: null })
  assert.deepEqual(
    updateStatusFrom({ status: 'available', version: '1.2.0', current_version: '1.1.0' }),
    { status: 'available', version: '1.2.0', error: null },
  )
  assert.deepEqual(updateStatusFrom({ error: new Error('offline') }), { status: 'error', version: null, error: 'Error: offline' })
  assert.deepEqual(updateStatusFrom({ error: 'no manifest' }), { status: 'error', version: null, error: 'no manifest' })
})

const NEVER = 'update.card.lastChecked{"time":"update.card.never"}'
const AT_9 = 'update.card.lastChecked{"time":"@9"}'

test('updateLine: not checked yet says so after the label and offers the check', () => {
  assert.deepEqual(line({}), { lastChecked: NEVER, text: null, check: 'check', install: 'none' })
})

test('updateLine: once checked, the label gives the time of the last check whatever the outcome', () => {
  for (const over of [{ status: 'up_to_date' }, { status: 'available', version: '1.2.0' }, { status: 'error', error: 'offline' }]) {
    assert.equal(line({ ...over, lastCheckedAt: 9 }).lastChecked, AT_9)
  }
})

test('updateLine: checking locks the check and says nothing yet', () => {
  assert.deepEqual(line({ status: 'checking', lastCheckedAt: 9 }), { lastChecked: AT_9, text: null, check: 'checking', install: 'none' })
})

test('updateLine: up to date, available, error', () => {
  assert.deepEqual(line({ status: 'up_to_date', lastCheckedAt: 9 }), {
    lastChecked: AT_9,
    text: 'update.card.upToDate',
    check: 'check',
    install: 'none',
  })
  assert.deepEqual(line({ status: 'available', version: '1.2.0' }), {
    lastChecked: NEVER,
    text: 'update.available{"version":"1.2.0"}',
    check: 'check',
    install: 'install',
  })
  assert.equal(line({ status: 'available', version: '1.2.0', installing: true }).install, 'installing')
  assert.deepEqual(line({ status: 'error', error: 'offline' }), {
    lastChecked: NEVER,
    text: 'update.card.error{"error":"offline"}',
    check: 'check',
    install: 'none',
  })
})

test('updateLine: switched off and unsupported builds keep the label but offer nothing', () => {
  assert.deepEqual(line({ enabled: false, status: 'available', version: '1.2.0' }), {
    lastChecked: NEVER,
    text: 'update.card.disabled',
    check: 'none',
    install: 'none',
  })
  assert.deepEqual(line({ status: 'unsupported', lastCheckedAt: 9 }), {
    lastChecked: AT_9,
    text: 'update.card.unsupported',
    check: 'none',
    install: 'none',
  })
})
