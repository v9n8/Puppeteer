// Unit tests for lib/settingsBackup.ts: the opt-in features of the backup import dialog and the accounts to sign in.
// Run: node --test src/lib/__tests__/settingsBackup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { featureLabelKey, featureRiskKey, signInKindKey, tickedFeatureIds } from '../settingsBackup.ts'

const offered = ['library.skills_global', 'orchestration.schedules', 'integrations.inbox_api']

test('only ticked ids the backup offered are sent, in offered order', () => {
  const checked = { 'integrations.inbox_api': true, 'orchestration.schedules': true, 'library.skills_global': false, 'x.unknown': true }
  assert.deepEqual(tickedFeatureIds(offered, checked), ['orchestration.schedules', 'integrations.inbox_api'])
})

test('nothing ticked sends an empty list', () => {
  assert.deepEqual(tickedFeatureIds(offered, {}), [])
  assert.deepEqual(tickedFeatureIds([], { 'orchestration.schedules': true }), [])
})

test('labels reuse the Features page names, risks live under importConsent', () => {
  assert.equal(featureLabelKey('orchestration.schedules'), 'features.prop.orchestration.schedules')
  assert.equal(featureRiskKey('orchestration.schedules'), 'features.importConsent.risk.orchestration.schedules')
})

test('each account kind to sign in reuses its Accounts / Connections type name', () => {
  assert.equal(signInKindKey('claude'), 'settings.accounts.typeClaude')
  assert.equal(signInKindKey('codex'), 'settings.accounts.typeCodex')
  assert.equal(signInKindKey('azure'), 'settings.connections.types.azure')
})
