// Unit tests for lib/offChoiceHint.ts ("Add channel" / "Add connection" menus
// naming the types whose switch is off) and its wiring in both menus.
// Run: node --test src/lib/__tests__/offChoiceHint.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { offChoices } from '../offChoiceHint.ts'
import { CHANNEL_TYPES } from '../channelTypes.ts'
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
    mod('integrations', ['integrations.google', 'integrations.slack', 'integrations.discord', 'integrations.telegram']),
  ]
}
const ALL = [
  'infra_access.aws', 'infra_access.azure',
  'integrations.google', 'integrations.slack', 'integrations.discord', 'integrations.telegram',
]
const lookup = (messages, key) => key.split('.').reduce((o, k) => (o == null ? undefined : o[k]), messages)
const locale = (lang, ns) => JSON.parse(read(`src/i18n/locales/${lang}/${ns}.json`))

test('channels: Slack on, Discord and Telegram off → Discord, then Telegram once by its switch name', () => {
  const t = tree(['integrations.slack', 'infra_access.aws', 'infra_access.azure', 'integrations.google'])
  assert.deepEqual(offChoices(CHANNEL_TYPES, t), {
    features: ['integrations.discord', 'integrations.telegram'],
    labelKeys: ['channels.types.discord', 'features.prop.integrations.telegram'],
  })
})

test('every type on → nothing (the menu stays as it was)', () => {
  const t = tree(ALL)
  assert.deepEqual(offChoices(CHANNEL_TYPES, t), { features: [], labelKeys: [] })
  assert.deepEqual(offChoices(CONNECTION_TYPES, t), { features: [], labelKeys: [] })
})

test('channels: Slack off, Discord and Telegram on → Slack', () => {
  const t = tree(['integrations.discord', 'integrations.telegram'])
  assert.deepEqual(offChoices(CHANNEL_TYPES, t), { features: ['integrations.slack'], labelKeys: ['channels.types.slack'] })
})

test('connections: AWS, Azure, Google off → the three in registry order; GitHub and GitLab never listed', () => {
  const t = tree(['integrations.slack'])
  assert.deepEqual(offChoices(CONNECTION_TYPES, t), {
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
  assert.deepEqual(offChoices(CHANNEL_TYPES, t).features, ['integrations.slack', 'integrations.discord', 'integrations.telegram'])
  assert.deepEqual(offChoices(CONNECTION_TYPES, t).features, ['infra_access.aws', 'infra_access.azure', 'integrations.google'])
})

test('empty tree (not loaded, or the read failed) → nothing; a feature the tree does not know → skipped', () => {
  assert.deepEqual(offChoices(CHANNEL_TYPES, []), { features: [], labelKeys: [] })
  const t = tree(['integrations.slack'])
  const types = [{ feature: 'integrations.nope', labelKey: 'x' }, { labelKey: 'y' }, ...CHANNEL_TYPES]
  assert.deepEqual(offChoices(types, t).features, ['integrations.discord', 'integrations.telegram'])
})

test('every label key resolves in en and vi', () => {
  const keys = [
    ...offChoices(CHANNEL_TYPES, tree([])).labelKeys,
    ...offChoices(CONNECTION_TYPES, tree([])).labelKeys,
  ]
  assert.equal(keys.length, 6)
  for (const lang of ['en', 'vi']) {
    for (const key of keys) {
      const [ns, ...rest] = key.split('.')
      assert.equal(typeof lookup(locale(lang, ns), rest.join('.')), 'string', `${lang}: ${key}`)
    }
    assert.equal(typeof locale(lang, 'offChoice').off, 'string', `${lang}: offChoice.off`)
  }
})

test('wiring: both Add menus end with the hint; the hint renders only while something is off', () => {
  for (const [path, list] of [
    ['src/components/settings/ChannelsSettings.vue', 'CHANNEL_TYPES'],
    ['src/components/settings/ConnectionsSettings.vue', 'CONNECTION_TYPES'],
  ]) {
    const src = read(path)
    const hint = src.indexOf(`<OffChoiceHint :types="${list}" />`)
    const items = src.indexOf('<DropdownItem v-for="def in types"')
    const end = src.indexOf('</DropdownMenu>', items)
    assert.ok(hint > items && hint < end, `${path}: hint after the items, inside the menu`)
  }
  const block = read('src/components/settings/OffChoiceHint.vue')
  assert.ok(block.includes('offChoices(props.types, features.tree)'))
  assert.ok(block.includes('<FeatureOffHint :features="off.features"'))
  assert.ok(block.includes('v-if="off.features.length"'))
})
