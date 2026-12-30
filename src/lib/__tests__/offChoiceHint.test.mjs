// Unit tests for lib/offChoiceHint.ts (the "Add connection" menu naming the
// types whose switch is off) and its wiring in that menu.
// Run: node --test src/lib/__tests__/offChoiceHint.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { offChoices } from '../offChoiceHint.ts'
import { CONNECTION_TYPES } from '../connectionTypes.ts'

const root = new URL('../../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, root), 'utf8')

const prop = (id, effective) => ({
  id, stored: null, effective, locked: false, default: effective, degraded: [], reason_key: null,
})
// `on` lists the props that are on; both modules are on unless listed in `offModules`.
const tree = (on, offModules = []) => {
  const mod = (module, ids) => {
    const enabled = !offModules.includes(module)
    return { module, enabled, locked: false, props: ids.map((id) => prop(id, enabled && on.includes(id))) }
  }
  return [
    mod('infra_access', ['infra_access.aws', 'infra_access.azure']),
    mod('integrations', ['integrations.google']),
  ]
}
const ALL = ['infra_access.aws', 'infra_access.azure', 'integrations.google']
const lookup = (messages, key) => key.split('.').reduce((o, k) => (o == null ? undefined : o[k]), messages)
const locale = (lang, ns) => JSON.parse(read(`src/i18n/locales/${lang}/${ns}.json`))

// Two types behind one switch (the AWS one), one type alone (Azure).
const SHARED = [
  { feature: 'infra_access.aws', labelKey: 'a.one' },
  { feature: 'infra_access.azure', labelKey: 'b.azure' },
  { feature: 'infra_access.aws', labelKey: 'a.two' },
]

test('a switch shared by two types is named once by its switch name; a lone type keeps its own name', () => {
  assert.deepEqual(offChoices(SHARED, tree([])), {
    features: ['infra_access.aws', 'infra_access.azure'],
    labelKeys: ['features.prop.infra_access.aws', 'b.azure'],
  })
  assert.deepEqual(offChoices(SHARED, tree(['infra_access.aws'])), { features: ['infra_access.azure'], labelKeys: ['b.azure'] })
})

test('every type on → nothing (the menu stays as it was)', () => {
  assert.deepEqual(offChoices(CONNECTION_TYPES, tree(ALL)), { features: [], labelKeys: [] })
})

test('connections: AWS, Azure, Google off → the three in registry order; GitHub and GitLab never listed', () => {
  assert.deepEqual(offChoices(CONNECTION_TYPES, tree([])), {
    features: ['infra_access.aws', 'infra_access.azure', 'integrations.google'],
    labelKeys: ['settings.connections.types.aws', 'settings.connections.types.azure', 'settings.connections.types.google'],
  })
})

test('a prop of a module that is off is listed', () => {
  const t = tree(['integrations.google'], ['infra_access'])
  assert.deepEqual(offChoices(CONNECTION_TYPES, t).features, ['infra_access.aws', 'infra_access.azure'])
})

test('order follows the types, not the tree', () => {
  const t = tree([]).reverse().map((m) => ({ ...m, props: [...m.props].reverse() }))
  assert.deepEqual(offChoices(CONNECTION_TYPES, t).features, ['infra_access.aws', 'infra_access.azure', 'integrations.google'])
})

test('empty tree (not loaded, or the read failed) → nothing; a feature the tree does not know → skipped', () => {
  assert.deepEqual(offChoices(CONNECTION_TYPES, []), { features: [], labelKeys: [] })
  const t = tree(['infra_access.aws'])
  const types = [{ feature: 'integrations.nope', labelKey: 'x' }, { labelKey: 'y' }, ...CONNECTION_TYPES]
  assert.deepEqual(offChoices(types, t).features, ['infra_access.azure', 'integrations.google'])
})

test('every label key resolves in en and vi', () => {
  const keys = offChoices(CONNECTION_TYPES, tree([])).labelKeys
  assert.equal(keys.length, 3)
  for (const lang of ['en', 'vi']) {
    for (const key of keys) {
      const [ns, ...rest] = key.split('.')
      assert.equal(typeof lookup(locale(lang, ns), rest.join('.')), 'string', `${lang}: ${key}`)
    }
    assert.equal(typeof locale(lang, 'offChoice').off, 'string', `${lang}: offChoice.off`)
  }
})

test('wiring: the Add menu ends with the hint; the hint renders only while something is off', () => {
  const path = 'src/components/settings/ConnectionsSettings.vue'
  const src = read(path)
  const hint = src.indexOf('<OffChoiceHint :types="CONNECTION_TYPES" />')
  const items = src.indexOf('<DropdownItem v-for="def in types"')
  const end = src.indexOf('</DropdownMenu>', items)
  assert.ok(hint > items && hint < end, `${path}: hint after the items, inside the menu`)
  const block = read('src/components/settings/OffChoiceHint.vue')
  assert.ok(block.includes('offChoices(props.types, features.tree)'))
  assert.ok(block.includes('<FeatureOffHint :features="off.features"'))
  assert.ok(block.includes('v-if="off.features.length"'))
})
