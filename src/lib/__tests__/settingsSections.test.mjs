// Unit tests for lib/settingsSections.ts (Settings nav groups + feature gating).
// Run: node --test src/lib/__tests__/settingsSections.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  SETTINGS_GROUPS, SETTINGS_SECTIONS, groupLabelKey, isSettingsSectionId, resolveSettingsPlace, settingsCrumbKeys,
  featuresPlace, settingsHref, settingsLocation, mcpLegacyLocation, settingsNav, settingsPlaceFromRoute, settingsRedirect,
} from '../settingsSections.ts'

const prop = (id, effective) => ({
  id, stored: null, effective, locked: false, default: effective, degraded: [], reason_key: null,
})
// Every gated section's feature, switched on or off together.
const treeAll = (on) => [
  { module: 'app', enabled: true, locked: false, props: [prop('app.command_palette', on)] },
  { module: 'infra_access', enabled: on, locked: false, props: [prop('infra_access.aws', on), prop('infra_access.azure', on)] },
  { module: 'integrations', enabled: on, locked: false, props: [prop('integrations.google', on)] },
  { module: 'productivity', enabled: on, locked: false, props: [prop('productivity.notes', on)] },
  { module: 'remote', enabled: on, locked: false, props: [prop('remote.remote_control', on)] },
]
const shape = (nav) => nav.map((g) => [g.id, g.sections.map((s) => s.id)])

test('every section belongs to a known group, ids are unique', () => {
  const groups = new Set(SETTINGS_GROUPS.map((g) => g.id))
  for (const s of SETTINGS_SECTIONS) assert.ok(groups.has(s.group), `${s.id} → ${s.group}`)
  assert.equal(new Set(SETTINGS_SECTIONS.map((s) => s.id)).size, SETTINGS_SECTIONS.length)
})

test('settingsNav: all features on → four groups in order, every section listed', () => {
  assert.deepEqual(shape(settingsNav(SETTINGS_SECTIONS, treeAll(true))), [
    ['general', ['general', 'flags', 'features', 'shortcuts']],
    ['ai', ['engines', 'model', 'ai', 'styles', 'translate', 'memory', 'limits', 'routing']],
    ['connections', ['connections', 'mcp']],
    ['system', ['backup', 'devices', 'storage', 'about']],
  ])
})

test('settingsNav: features off hide their sections, ungated ones stay', () => {
  assert.deepEqual(shape(settingsNav(SETTINGS_SECTIONS, treeAll(false))), [
    ['general', ['general', 'flags', 'features']],
    ['ai', ['engines', 'model', 'ai', 'styles', 'translate', 'memory', 'limits', 'routing']],
    ['connections', ['connections', 'mcp']],
    ['system', ['backup', 'storage', 'about']],
  ])
})

test('settingsNav: Remote control shows only while its switch is on; Backup always shows', () => {
  const system = (tree) => settingsNav(SETTINGS_SECTIONS, tree).find((g) => g.id === 'system').sections.map((s) => s.id)
  const remote = (enabled, effective, unavailable = false) => [
    { module: 'remote', enabled, locked: false, unavailable, props: [{ ...prop('remote.remote_control', effective), unavailable }] },
  ]
  assert.deepEqual(system(remote(true, true)), ['backup', 'devices', 'storage', 'about'])
  // Module on, the Remote control switch off.
  assert.deepEqual(system(remote(true, false)), ['backup', 'storage', 'about'])
  // Module off (its props read off too).
  assert.deepEqual(system(remote(false, false)), ['backup', 'storage', 'about'])
  // Locked off for this release.
  assert.deepEqual(system(remote(false, false, true)), ['backup', 'storage', 'about'])
  // Tree not loaded yet.
  assert.deepEqual(system([]), ['backup', 'storage', 'about'])
})

test('settingsNav: a group whose sections are all off gets no heading', () => {
  const sections = [
    { id: 'a', group: 'general' },
    { id: 'b', group: 'connections', feature: 'infra_access.aws' },
    { id: 'c', group: 'system' },
  ]
  const off = [{ module: 'infra_access', enabled: false, locked: false, props: [prop('infra_access.aws', false)] }]
  assert.deepEqual(shape(settingsNav(sections, off)), [['general', ['a']], ['system', ['c']]])
  const on = [{ module: 'infra_access', enabled: true, locked: false, props: [prop('infra_access.aws', true)] }]
  assert.deepEqual(shape(settingsNav(sections, on)), [['general', ['a']], ['connections', ['b']], ['system', ['c']]])
})

test('settingsNav: groups follow SETTINGS_GROUPS order, not the input order', () => {
  const sections = [{ id: 'd', group: 'system' }, { id: 'x', group: 'ai' }, { id: 'g', group: 'general' }]
  assert.deepEqual(settingsNav(sections, []).map((g) => g.id), ['general', 'ai', 'system'])
})

test('group and section labels exist in en and vi', () => {
  for (const locale of ['en', 'vi']) {
    // A label key starts with its namespace (`settings.sections.general`).
    const msgs = (ns) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${locale}/${ns}.json`, import.meta.url), 'utf8'))
    const get = (key) => key.split('.').slice(1).reduce((o, k) => o?.[k], msgs(key.split('.')[0]))
    for (const g of SETTINGS_GROUPS) assert.equal(typeof get(groupLabelKey(g.id)), 'string', `${locale} ${g.labelKey}`)
    for (const s of SETTINGS_SECTIONS) assert.equal(typeof get(s.labelKey), 'string', `${locale} ${s.labelKey}`)
  }
})

test('resolveSettingsPlace: current ids, merged old ids, tabs and connection filters', () => {
  assert.deepEqual(resolveSettingsPlace('memory'), { section: 'memory' })
  assert.deepEqual(resolveSettingsPlace('model'), { section: 'model' })
  assert.deepEqual(resolveSettingsPlace('claude'), { section: 'engines' })
  assert.deepEqual(resolveSettingsPlace('usage'), { section: 'limits' })
  assert.deepEqual(resolveSettingsPlace('sessions'), { section: 'limits' })
  assert.deepEqual(resolveSettingsPlace('limits'), { section: 'limits' })
  assert.deepEqual(resolveSettingsPlace('remote'), { section: 'devices' })
  assert.deepEqual(resolveSettingsPlace('sync'), { section: 'backup' })
  assert.deepEqual(resolveSettingsPlace('backup'), { section: 'backup' })
  assert.deepEqual(resolveSettingsPlace('palette'), { section: 'shortcuts', shortcutsTab: 'palette' })
  assert.deepEqual(resolveSettingsPlace('keymap'), { section: 'shortcuts', shortcutsTab: 'keymap' })
  assert.deepEqual(resolveSettingsPlace('shortcuts'), { section: 'shortcuts' })
  assert.deepEqual(resolveSettingsPlace('google'), { section: 'connections', connectionsFilter: 'google' })
})

test('notes: the old section lands on Features (its one option moved into the Notes screen)', () => {
  assert.equal(isSettingsSectionId('notes'), false)
  assert.deepEqual(resolveSettingsPlace('notes'), { section: 'features' })
  assert.deepEqual(settingsRedirect({ section: 'notes' }), { path: '/settings/features', query: {} })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'notes' }, {}), { section: 'features' })
  assert.equal(settingsHref(settingsLocation({ section: 'features' })), '/settings/features')
})

test('inbox: the removed Inbox API section lands on General', () => {
  assert.equal(isSettingsSectionId('inbox'), false)
  assert.equal(resolveSettingsPlace('inbox'), null)
  assert.deepEqual(settingsRedirect({ section: 'inbox' }), { path: '/settings/general', query: {} })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'inbox' }, {}), { section: 'general' })
})

test('resolveSettingsPlace: no section or an unknown one keeps what is open', () => {
  assert.equal(resolveSettingsPlace(undefined), null)
  assert.equal(resolveSettingsPlace(['ai']), null)
  assert.equal(resolveSettingsPlace('nope'), null)
})

test('settingsRedirect: every old id of resolveSettingsPlace lands on its route', () => {
  const cases = {
    claude: ['/settings/engines', {}],
    engine: ['/settings/engines', {}],
    usage: ['/settings/limits', {}],
    sessions: ['/settings/limits', {}],
    remote: ['/settings/devices', {}],
    sync: ['/settings/backup', {}],
    backup: ['/settings/backup', {}],
    palette: ['/settings/shortcuts', { tab: 'palette' }],
    keymap: ['/settings/shortcuts', { tab: 'keymap' }],
    github: ['/settings/connections', { type: 'github' }],
    gitlab: ['/settings/connections', { type: 'gitlab' }],
    aws: ['/settings/connections', { type: 'aws' }],
    azure: ['/settings/connections', { type: 'azure' }],
    google: ['/settings/connections', { type: 'google' }],
  }
  for (const [id, [path, query]] of Object.entries(cases)) {
    assert.deepEqual(settingsRedirect({ section: id }), { path, query }, id)
  }
})

test('settingsRedirect: current ids, no id and unknown ids', () => {
  for (const s of SETTINGS_SECTIONS) {
    assert.deepEqual(settingsRedirect({ section: s.id }), { path: `/settings/${s.id}`, query: {} }, s.id)
  }
  assert.deepEqual(settingsRedirect({}), { path: '/settings/general', query: {} })
  assert.deepEqual(settingsRedirect({ section: 'nope' }), { path: '/settings/general', query: {} })
  assert.deepEqual(settingsRedirect({ section: ['ai'] }), { path: '/settings/general', query: {} })
})

test("settingsRedirect: the link's other query keys are kept", () => {
  assert.deepEqual(settingsRedirect({ section: 'github', new: '1', junk: ['a'] }), {
    path: '/settings/connections',
    query: { new: '1', type: 'github' },
  })
})

test('settingsPlaceFromRoute: section, tab and filter from the route', () => {
  assert.deepEqual(settingsPlaceFromRoute({ section: 'memory' }, {}), { section: 'memory' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'backup' }), { section: 'backup' })
  assert.deepEqual(
    settingsPlaceFromRoute({ section: 'connections' }, { type: 'google' }),
    { section: 'connections', connectionsFilter: 'google' },
  )
  assert.deepEqual(settingsPlaceFromRoute({ section: 'shortcuts' }, { tab: 'keymap' }), { section: 'shortcuts', shortcutsTab: 'keymap' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'keymap' }, {}), { section: 'shortcuts', shortcutsTab: 'keymap' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'shortcuts' }, { tab: 'nope' }), { section: 'shortcuts' })
  // Old ids in the path resolve like a deep link; unknown ones show General.
  assert.deepEqual(settingsPlaceFromRoute({ section: 'github' }, {}), { section: 'connections', connectionsFilter: 'github' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'nope' }, {}), { section: 'general' })
  assert.deepEqual(settingsPlaceFromRoute({}, {}), { section: 'general' })
  // A tab / filter that isn't known or doesn't belong to the section is ignored.
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'nope', type: 'github' }), { section: 'devices' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'general' }, { tab: 'remote' }), { section: 'general' })
})

test('settingsLocation / settingsHref round-trip through settingsPlaceFromRoute', () => {
  const places = [
    { section: 'general' },
    { section: 'devices' },
    { section: 'backup' },
    { section: 'shortcuts', shortcutsTab: 'keymap' },
    { section: 'connections', connectionsFilter: 'azure' },
  ]
  for (const p of places) {
    const loc = settingsLocation(p)
    assert.deepEqual(settingsPlaceFromRoute({ section: loc.path.split('/')[2] }, loc.query), p)
  }
  assert.equal(settingsHref(settingsLocation({ section: 'memory' })), '/settings/memory')
  assert.equal(settingsHref(settingsLocation({ section: 'backup', row: 'devices-backup' })), '/settings/backup?row=devices-backup')
})

test('old Backup links (a tab of Devices, once Sync) land on the Backup section', () => {
  const land = (query) => {
    const loc = settingsRedirect(query)
    return settingsPlaceFromRoute({ section: loc.path.split('/')[2] }, loc.query)
  }
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'backup' }), { section: 'backup' })
  assert.deepEqual(
    settingsPlaceFromRoute({ section: 'devices' }, { tab: 'backup', row: 'devices-backup' }),
    { section: 'backup', row: 'devices-backup' },
  )
  assert.deepEqual(
    settingsPlaceFromRoute({ section: 'devices' }, { row: 'devices-backup' }),
    { section: 'backup', row: 'devices-backup' },
  )
  assert.deepEqual(settingsPlaceFromRoute({ section: 'sync' }, {}), { section: 'backup' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'backup' }, {}), { section: 'backup' })
  assert.deepEqual(land({ section: 'sync' }), { section: 'backup' })
  assert.deepEqual(land({ section: 'backup' }), { section: 'backup' })
  assert.deepEqual(land({ section: 'devices', tab: 'backup' }), { section: 'backup' })
  // The Remote tab is all that is left of Devices; any other tab is ignored.
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'remote' }), { section: 'devices' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'garbage' }), { section: 'devices' })
  assert.deepEqual(land({ section: 'remote' }), { section: 'devices' })
  assert.deepEqual(land({ section: 'devices' }), { section: 'devices' })
  // Back to a link: no `tab=` is written for either section any more.
  assert.equal(settingsHref(settingsLocation(land({ section: 'devices', tab: 'backup' }))), '/settings/backup')
  assert.equal(settingsHref(settingsLocation(land({ section: 'remote' }))), '/settings/devices')
})

test('isSettingsSectionId and settingsCrumbKeys', () => {
  assert.equal(isSettingsSectionId('memory'), true)
  assert.equal(isSettingsSectionId('github'), false)
  assert.equal(isSettingsSectionId(undefined), false)
  assert.deepEqual(settingsCrumbKeys('general'), ['settings.title', 'settings.groups.general', 'settings.sections.general'])
  assert.deepEqual(
    settingsCrumbKeys('connections'),
    ['settings.title', 'settings.groups.connections', 'settings.sections.connections'],
  )
})

test('mcp: a section of the connections group, after Connections', () => {
  const ids = SETTINGS_SECTIONS.filter((s) => s.group === 'connections').map((s) => s.id)
  assert.deepEqual(ids, ['connections', 'mcp'])
  assert.deepEqual(resolveSettingsPlace('mcp'), { section: 'mcp' })
  assert.deepEqual(settingsRedirect({ section: 'mcp' }), { path: '/settings/mcp', query: {} })
  // The selection rides along, so the Settings window can open on it too.
  assert.deepEqual(settingsPlaceFromRoute({ section: 'mcp' }, { id: 'x' }), { section: 'mcp', mcpServerId: 'x' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'mcp' }, { new: '1' }), { section: 'mcp', mcpNew: true })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'mcp' }, { id: '', new: '0' }), { section: 'mcp' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'general' }, { id: 'x', new: '1' }), { section: 'general' })
})

test('channels: the removed Channels section and its old links land on General', () => {
  assert.equal(isSettingsSectionId('channels'), false)
  assert.equal(resolveSettingsPlace('channels'), null)
  // The old `?section=` link: General, its other query keys kept as they came.
  assert.deepEqual(settingsRedirect({ section: 'channels', type: 'slack' }), { path: '/settings/general', query: { type: 'slack' } })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'channels' }, { type: 'slack' }), { section: 'general' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'connections' }, { type: 'slack' }), { section: 'connections' })
})

test('mcp: a selection link is the same route as an old MCP link, both ways', () => {
  assert.deepEqual(settingsLocation({ section: 'mcp', mcpServerId: 'x' }), mcpLegacyLocation({}, 'x'))
  assert.deepEqual(settingsLocation({ section: 'mcp', mcpNew: true }), mcpLegacyLocation({ new: '1' }))
  for (const p of [{ section: 'mcp', mcpServerId: 'x' }, { section: 'mcp', mcpNew: true }]) {
    const loc = settingsLocation(p)
    assert.deepEqual(settingsPlaceFromRoute({ section: 'mcp' }, loc.query), p)
  }
})

test('mcpLegacyLocation: /mcp, /mcp/new and /mcp/<id>/edit land on Settings › MCP', () => {
  assert.deepEqual(mcpLegacyLocation({}), { path: '/settings/mcp', query: {} })
  assert.deepEqual(mcpLegacyLocation({ id: 'abc' }), { path: '/settings/mcp', query: { id: 'abc' } })
  assert.deepEqual(mcpLegacyLocation({ id: 'builtin:google' }), { path: '/settings/mcp', query: { id: 'builtin:google' } })
  assert.deepEqual(mcpLegacyLocation({ new: '1' }), { path: '/settings/mcp', query: { new: '1' } })
  assert.deepEqual(mcpLegacyLocation({ new: '0', other: 'z' }), { path: '/settings/mcp', query: {} })
  assert.deepEqual(mcpLegacyLocation({}, 'abc'), { path: '/settings/mcp', query: { id: 'abc' } })
})

test('release of the About section survives the route and the window hand-off (F-R1-5)', () => {
  const place = settingsPlaceFromRoute({ section: 'about' }, { release: '1.2.0' })
  assert.equal(place.release, '1.2.0')
  assert.deepEqual(settingsLocation(place).query, { release: '1.2.0' })
  assert.equal(settingsPlaceFromRoute({ section: 'general' }, { release: '1.2.0' }).release, undefined)
})

test('Shortcuts section: the Shortcuts tab comes first and opens by default, before Quick commands', () => {
  const src = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
  const tabs = src('../../components/settings/ShortcutsSettings.vue')
  assert.match(tabs, /const TABS: ShortcutsTab\[\] = \['keymap', 'palette'\]/)
  assert.match(tabs, /defineModel<ShortcutsTab>\('tab', \{ default: 'keymap' \}\)/)
  assert.match(src('../../views/SettingsView.vue'), /const shortcutsTab = ref<ShortcutsTab>\('keymap'\)/)
})

test('Command palette tab: named like the menu item and opens the real palette from its box', () => {
  const src = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
  const vue = src('../../components/CommandPaletteSettings.vue')
  // The box is a button that runs the palette's menu action, only where the palette is mounted.
  assert.match(vue, /const canTry = computed\(\(\) => isMenuActionBound\(PALETTE_ACTION\)\)/)
  assert.match(vue, /:disabled="!canTry"\s+@click="runMenuAction\(PALETTE_ACTION\)"/)
  assert.doesNotMatch(vue, /aria-hidden="true"/, 'no mock-up row left')
  for (const locale of ['en', 'vi']) {
    const settings = JSON.parse(src(`../../i18n/locales/${locale}/settings.json`))
    const menu = JSON.parse(src(`../../i18n/locales/${locale}/menu.json`))
    // "Bảng lệnh nhanh…" in the menu, "Bảng lệnh nhanh" on the tab (the English menu is Title Case).
    assert.equal(`${settings.shortcuts.tabs.palette}…`.toLowerCase(), menu.commandPalette.toLowerCase(), locale)
  }
})

test('features: a link names the switches to open, ?feature=a,b both ways', () => {
  assert.deepEqual(featuresPlace([]), { section: 'features' })
  const place = featuresPlace(['integrations.google', 'remote'])
  assert.deepEqual(place, { section: 'features', features: ['integrations.google', 'remote'] })
  assert.deepEqual(settingsLocation(place), { path: '/settings/features', query: { feature: 'integrations.google,remote' } })
  assert.equal(settingsHref(settingsLocation(place)), '/settings/features?feature=integrations.google%2Cremote')
  // The router hands the decoded value back.
  assert.deepEqual(settingsPlaceFromRoute({ section: 'features' }, { feature: 'integrations.google,remote' }), place)
  // An old id that now opens Features keeps the link's switches.
  assert.deepEqual(settingsPlaceFromRoute({ section: 'notes' }, { feature: 'productivity.notes' }), {
    section: 'features', features: ['productivity.notes'],
  })
})

test('features: ?feature= drops empty, malformed and repeated ids, and caps the list', () => {
  const read = (feature) => settingsPlaceFromRoute({ section: 'features' }, { feature })
  for (const bad of ['', ',,', ' , ', 'a b', 'x"]', 'a|b']) assert.deepEqual(read(bad), { section: 'features' }, bad)
  assert.deepEqual(read(' infra_access.aws , ,infra_access.aws,nope"'), { section: 'features', features: ['infra_access.aws'] })
  const many = Array.from({ length: 25 }, (_, i) => `m${i}`)
  assert.deepEqual(read(many.join(',')).features, many.slice(0, 20))
  assert.deepEqual(settingsPlaceFromRoute({ section: 'features' }, { feature: ['a', 'b'] }), { section: 'features' })
})

test('features: ?feature= belongs to Features only, other places keep their shape', () => {
  assert.deepEqual(settingsPlaceFromRoute({ section: 'general' }, { feature: 'remote' }), { section: 'general' })
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'backup', feature: 'remote' }), { section: 'backup' })
  assert.deepEqual(settingsLocation({ section: 'features', features: [] }), { path: '/settings/features', query: {} })
  assert.deepEqual(settingsLocation({ section: 'connections', connectionsFilter: 'aws' }), { path: '/settings/connections', query: { type: 'aws' } })
})

test('row: a link names the row to light in any section, ?row= both ways', () => {
  const place = { section: 'ai', row: 'ai-blockUserHooks' }
  assert.deepEqual(settingsLocation(place), { path: '/settings/ai', query: { row: 'ai-blockUserHooks' } })
  assert.equal(settingsHref(settingsLocation(place)), '/settings/ai?row=ai-blockUserHooks')
  assert.deepEqual(settingsPlaceFromRoute({ section: 'ai' }, { row: 'ai-blockUserHooks' }), place)
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'backup', row: 'devices-x.y' }), {
    section: 'backup', row: 'devices-x.y',
  })
})

test('row: ?row= drops ids that could break out of the row selector, or are too long', () => {
  const read = (row) => settingsPlaceFromRoute({ section: 'ai' }, { row })
  for (const bad of ['a"]', 'a b', '', 'a]', "a'", 'a'.repeat(65), ['ai-x'], 1, undefined]) {
    assert.deepEqual(read(bad), { section: 'ai' }, String(bad))
  }
  assert.deepEqual(read('a'.repeat(64)), { section: 'ai', row: 'a'.repeat(64) })
})
