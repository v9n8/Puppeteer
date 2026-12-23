// Unit tests for lib/featureErrorToast.ts (the short "is turned off" toast and
// the switch ids its button opens). Run: node --test src/lib/__tests__/featureErrorToast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { featureDisabledIds } from '../featureGate.ts'
import { featureDisabledToast } from '../featureErrorToast.ts'

const fakeT = (key, params) => (params ? `${key}:${JSON.stringify(params)}` : key)

test('one prop id → that id, its name in the short message', () => {
  assert.deepEqual(featureDisabledIds('feature_disabled: integrations.slack'), ['integrations.slack'])
  assert.deepEqual(featureDisabledToast('feature_disabled: integrations.slack', fakeT), {
    message: 'errors.featureDisabled:{"name":"features.prop.integrations.slack"}',
    featureIds: ['integrations.slack'],
  })
})

test('many ids → all of them, names joined with a comma', () => {
  const err = 'feature_disabled: infra_access.aws, infra_access.azure'
  assert.deepEqual(featureDisabledIds(err), ['infra_access.aws', 'infra_access.azure'])
  assert.deepEqual(featureDisabledToast(err, fakeT), {
    message: 'errors.featureDisabled:{"name":"features.prop.infra_access.aws, features.prop.infra_access.azure"}',
    featureIds: ['infra_access.aws', 'infra_access.azure'],
  })
})

test('a module id → the module name', () => {
  assert.deepEqual(featureDisabledToast('feature_disabled: integrations', fakeT), {
    message: 'errors.featureDisabled:{"name":"features.module.integrations"}',
    featureIds: ['integrations'],
  })
})

test('an Error object is read through its text', () => {
  assert.deepEqual(featureDisabledIds(new Error('feature_disabled: x.y')), ['x.y'])
})

test('text after the ids is ignored, as featureErrorMessage does', () => {
  assert.deepEqual(featureDisabledIds('feature_disabled: a.b; extra'), ['a.b'])
})

test('database_busy → null: the switch could not be read, it may be on', () => {
  assert.equal(featureDisabledIds('database_busy: locked'), null)
  assert.equal(featureDisabledToast('database_busy: locked', fakeT), null)
})

test('any other error → null', () => {
  for (const err of ['boom', '', undefined, {}, 42]) {
    assert.equal(featureDisabledIds(err), null, String(err))
    assert.equal(featureDisabledToast(err, fakeT), null, String(err))
  }
})
