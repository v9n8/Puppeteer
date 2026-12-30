// Unit tests for lib/featureErrorToast.ts (the short "is turned off" toast and
// the switch ids its button opens). Run: node --test src/lib/__tests__/featureErrorToast.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { featureDisabledIds } from '../featureGate.ts'
import { featureDisabledToast } from '../featureErrorToast.ts'

const fakeT = (key, params) => (params ? `${key}:${JSON.stringify(params)}` : key)

test('one prop id → that id, its name in the short message', () => {
  assert.deepEqual(featureDisabledIds('feature_disabled: integrations.google'), ['integrations.google'])
  assert.deepEqual(featureDisabledToast('feature_disabled: integrations.google', fakeT), {
    message: 'errors.featureDisabled:{"name":"features.prop.integrations.google"}',
    featureIds: ['integrations.google'],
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

test('a feature locked off for this release: no switch to open, and no "turn on"', () => {
  const tree = [
    {
      module: 'remote',
      enabled: false,
      locked: false,
      unavailable: true,
      props: [{ id: 'remote.web_push', stored: true, effective: false, locked: false, unavailable: true, default: true, degraded: [], reason_key: 'features.reason.unavailable' }],
    },
  ]
  assert.deepEqual(featureDisabledToast('feature_disabled: remote.web_push', fakeT, tree), {
    message: 'features.error.unavailable:{"name":"features.prop.remote.web_push"}',
    featureIds: [],
  })
  assert.deepEqual(featureDisabledToast(new Error('feature_disabled: remote.web_push, integrations'), fakeT, tree), {
    message: 'features.error.unavailable:{"name":"features.prop.remote.web_push, features.module.integrations"}',
    featureIds: [],
  }, 'inside an Error, with another id')
  assert.deepEqual(featureDisabledToast('feature_disabled: integrations', fakeT, tree), {
    message: 'errors.featureDisabled:{"name":"features.module.integrations"}',
    featureIds: ['integrations'],
  }, 'a switch that can be turned on keeps its button')
  assert.deepEqual(featureDisabledToast('feature_disabled: remote.web_push', fakeT), {
    message: 'errors.featureDisabled:{"name":"features.prop.remote.web_push"}',
    featureIds: ['remote.web_push'],
  }, 'no tree yet: the usual toast')
  assert.equal(featureDisabledToast('database_busy: locked', fakeT, tree), null)
})

test('the error toast passes the tree, so a feature locked off gets no "turn on" button', () => {
  const composable = readFileSync(new URL('../../composables/useFeatureErrorToast.ts', import.meta.url), 'utf8')
  assert.match(composable, /featureDisabledToast\(err, t, store\.tree\)/)
  assert.match(composable, /if \(!hit\.featureIds\.length\) \{\s*toast\.error\(hit\.message, opts\.duration\)\s*return/)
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
