// Unit tests for lib/featureHint.ts (which switch an off feature needs, and
// where the "Turn on in Features" link lands). Run: node --test src/lib/__tests__/featureHint.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { featureHintPath, featureRowId, featuresToReveal, switchesToFlip } from '../featureHint.ts'

const prop = (id, effective, extra = {}) => ({
  id, stored: null, effective, locked: false, default: effective, degraded: [], reason_key: null, ...extra,
})
const mod = (module, enabled, props, locked = false) => ({ module, enabled, locked, props })
// Registry order: app, infra_access, integrations, library, remote, text_tools.
const tree = () => [
  mod('app', true, [prop('app.command_palette', true, { locked: true })], true),
  mod('infra_access', true, [prop('infra_access.aws', false), prop('infra_access.azure', false)]),
  mod('integrations', true, [prop('integrations.google', false), prop('integrations.slack', true), prop('integrations.discord', false)]),
  mod('library', true, [prop('library.groups', false), prop('library.skills', true)]),
  mod('remote', false, [prop('remote.chat', false)]),
  mod('text_tools', true, [prop('text_tools.selection.translate', false)]),
]
const fakeT = (key) => `<${key}>`

test('switchesToFlip: module on, prop off → the prop', () => {
  assert.deepEqual(switchesToFlip(tree(), ['integrations.discord']), ['integrations.discord'])
  assert.deepEqual(switchesToFlip(tree(), ['text_tools.selection.translate']), ['text_tools.selection.translate'])
})

test('switchesToFlip: module off → the module, whether asked by module or by prop', () => {
  assert.deepEqual(switchesToFlip(tree(), ['remote']), ['remote'])
  assert.deepEqual(switchesToFlip(tree(), ['remote.chat']), ['remote'])
})

test('switchesToFlip: what is on, locked or unknown gives nothing', () => {
  assert.deepEqual(switchesToFlip(tree(), ['integrations.slack', 'app', 'app.command_palette', 'library']), [])
  assert.deepEqual(switchesToFlip(tree(), ['nope', 'integrations.nope']), [])
  assert.deepEqual(switchesToFlip(tree(), []), [])
})

test('switchesToFlip: a tree not loaded yet (empty) gives nothing', () => {
  assert.deepEqual(switchesToFlip([], ['integrations.discord', 'remote']), [])
})

test('switchesToFlip: a|b is on when either side is; both off → both switches', () => {
  assert.deepEqual(switchesToFlip(tree(), ['integrations.slack|integrations.discord']), [])
  assert.deepEqual(switchesToFlip(tree(), ['integrations.discord|remote.chat']), ['integrations.discord', 'remote'])
})

test('switchesToFlip: registry order, each switch once, whatever the input order', () => {
  assert.deepEqual(
    switchesToFlip(tree(), ['remote.chat', 'integrations.google', 'infra_access.azure', 'remote', 'infra_access.aws', 'integrations.google']),
    ['infra_access.aws', 'infra_access.azure', 'integrations.google', 'remote'],
  )
})

test('switchesToFlip: a hidden prop has no row to point at', () => {
  assert.deepEqual(switchesToFlip(tree(), ['library.groups']), [])
})

test('featureHintPath: the Settings trail and, per module, its switch names, all from i18n', () => {
  assert.deepEqual(featureHintPath(['infra_access.aws', 'infra_access.azure', 'integrations.google', 'remote'], fakeT), {
    base: '<settings.title> › <settings.groups.general> › <settings.sections.features>',
    groups: [
      { module: '<features.module.infra_access>', switches: ['<features.prop.infra_access.aws>', '<features.prop.infra_access.azure>'] },
      { module: '<features.module.integrations>', switches: ['<features.prop.integrations.google>'] },
      { module: '<features.module.remote>', switches: [] },
    ],
  })
  assert.deepEqual(featureHintPath(['text_tools.selection.translate'], fakeT).groups, [
    { module: '<features.module.text_tools>', switches: ['<features.prop.text_tools.selection.translate>'] },
  ])
  assert.deepEqual(featureHintPath([], fakeT).groups, [])
})

test('featureRowId: the data-settings-id of a module or prop row', () => {
  assert.equal(featureRowId('integrations'), 'feature:integrations')
  assert.equal(featureRowId('integrations.discord'), 'feature:integrations.discord')
})

test('featuresToReveal: props open their groups, rows lit in registry order', () => {
  assert.deepEqual(featuresToReveal(tree(), ['integrations.google', 'infra_access.azure', 'infra_access.aws']), {
    expand: ['infra_access', 'integrations'],
    rows: ['feature:infra_access.aws', 'feature:infra_access.azure', 'feature:integrations.google'],
  })
})

test('featuresToReveal: a module lights its always-visible row without opening the group', () => {
  assert.deepEqual(featuresToReveal(tree(), ['remote']), { expand: [], rows: ['feature:remote'] })
})

test('featuresToReveal: unknown and hidden ids are dropped; a|b parts are read', () => {
  assert.deepEqual(featuresToReveal(tree(), ['nope', 'library.groups']), { expand: [], rows: [] })
  assert.deepEqual(featuresToReveal(tree(), ['remote|integrations.discord']), {
    expand: ['integrations'],
    rows: ['feature:integrations.discord', 'feature:remote'],
  })
  assert.deepEqual(featuresToReveal([], ['remote']), { expand: [], rows: [] })
})
