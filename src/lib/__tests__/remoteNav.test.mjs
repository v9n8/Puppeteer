// Remote control as a screen of its own: the sidebar / Go menu / ⌘K row, the route,
// the old Settings links that now lead to it, and what left Settings with it.
// node cannot load lib/navigation.ts (it pulls in Vue), so its rows are read from the source.
// Run: node --test src/lib/__tests__/remoteNav.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { sidebarGroups } from '../sidebarNav.ts'
import { FALLBACK_PATH, fallbackPath, routeFeature } from '../featureGate.ts'
import { REMOTE_FEATURE } from '../remoteIndicator.ts'
import {
  REMOTE_PATH, SETTINGS_SECTIONS, isLegacyRemoteLink, settingsPlaceFromRoute, settingsRedirect,
} from '../settingsSections.ts'
import { SETTINGS_SEARCH_ROWS } from '../settingsSearchRows.ts'

const SRC = new URL('../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, SRC), 'utf8')

// The NAV_ROUTES rows as { path, group, feature?, sidebar? }, in source order.
const navRows = read('lib/navigation.ts')
  .split('\n')
  .filter((l) => /^\s*\{ path: '/.test(l))
  .map((l) => ({
    line: l,
    id: l.match(/path: '([^']+)'/)[1],
    group: l.match(/group: '([^']+)'/)[1],
    feature: l.match(/feature: '([^']+)'/)?.[1],
    ...(/sidebar: false/.test(l) ? { sidebar: false } : {}),
  }))

const remoteModule = ({ enabled = true, effective = true, unavailable = false } = {}) => ({
  module: 'remote', enabled, locked: false, unavailable,
  props: [{ id: REMOTE_FEATURE, effective, unavailable }],
})
const vps = { module: 'infra_access', enabled: true, locked: false, unavailable: false, props: [{ id: 'infra_access.vps', effective: true }] }
const agentGroup = (tree) => sidebarGroups(navRows, tree).find((g) => g.id === 'agent')?.items.map((i) => i.id)

test('NAV_ROUTES: /remote is a beta Agent row right after Servers, gated by the Remote control switch', () => {
  const i = navRows.findIndex((r) => r.id === REMOTE_PATH)
  assert.ok(i > 0, 'no /remote row')
  assert.equal(navRows[i - 1].id, '/servers')
  const { line } = navRows[i]
  assert.match(line, /labelKey: 'nav\.remote'/)
  assert.match(line, /icon: Smartphone\b/)
  assert.match(line, /group: 'agent'/)
  assert.match(line, /\bbeta: true\b/)
  assert.equal(navRows[i].feature, REMOTE_FEATURE)
  assert.equal(REMOTE_FEATURE, 'remote.remote_control')
  for (const lang of ['en', 'vi']) assert.ok(JSON.parse(read(`i18n/locales/${lang}/nav.json`)).remote?.trim(), lang)
})

test('sidebar: /remote follows Servers while Remote control is on, and is gone otherwise', () => {
  assert.deepEqual(agentGroup([vps, remoteModule()]), ['/library', '/servers', '/remote'])
  assert.deepEqual(agentGroup([vps, remoteModule({ effective: false })]), ['/library', '/servers'])
  assert.deepEqual(agentGroup([vps, remoteModule({ enabled: false, effective: false })]), ['/library', '/servers'])
  assert.deepEqual(agentGroup([vps, remoteModule({ enabled: false, effective: false, unavailable: true })]), ['/library', '/servers'])
  assert.deepEqual(agentGroup([]), ['/library'])
})

test('router gate: /remote belongs to the switch and falls back while it is off', () => {
  const routes = navRows.map((r) => ({ path: r.id, feature: r.feature }))
  assert.equal(routeFeature(REMOTE_PATH, routes), REMOTE_FEATURE)
  assert.equal(fallbackPath(REMOTE_PATH, routes, [remoteModule({ effective: false })]), FALLBACK_PATH)
  assert.equal(fallbackPath(REMOTE_PATH, routes, [remoteModule()]), null)
})

test('old Remote links of Settings mean the Remote control screen; their Backup links do not', () => {
  for (const [section, query] of [['devices', {}], ['devices', { tab: 'remote' }], ['remote', {}], ['remote', { tab: 'x' }],
    ['devices', { tab: 'remote', row: 'devices-relayUrl' }]]) {
    assert.equal(isLegacyRemoteLink(section, query), true, `${section} ${JSON.stringify(query)}`)
  }
  for (const [section, query] of [['devices', { tab: 'backup' }], ['remote', { tab: 'backup' }], ['devices', { row: 'devices-backup' }],
    ['backup', {}], ['sync', {}], ['general', {}], [undefined, {}], [['devices'], {}]]) {
    assert.equal(isLegacyRemoteLink(section, query), false, `${section} ${JSON.stringify(query)}`)
  }
})

test('Backup links still land on Backup', () => {
  assert.deepEqual(settingsPlaceFromRoute({ section: 'devices' }, { tab: 'backup', row: 'devices-backup' }), { section: 'backup', row: 'devices-backup' })
  assert.equal(settingsRedirect({ section: 'backup' }).path, '/settings/backup')
  assert.equal(settingsRedirect({ section: 'sync' }).path, '/settings/backup')
  assert.equal(settingsRedirect({ section: 'remote', tab: 'backup' }).path, '/settings/backup')
})

test('router: the old-link check runs before any Settings window opens; /remote lazy-loads its view', () => {
  const src = read('router/index.ts')
  const guard = src.slice(src.indexOf('async function settingsGuard'))
  const legacy = guard.indexOf('isLegacyRemoteLink(')
  assert.ok(legacy > 0 && legacy < guard.indexOf('screenGuard(') && legacy < guard.indexOf('openSettingsWindow('))
  assert.match(guard, /if \(!IS_SESSION_WINDOW\) return REMOTE_PATH/)
  assert.match(src.replace(/\s+/g, ' '), /\{ path: '\/remote', name: 'remote', component: \(\) => import\('\.\.\/views\/RemoteView\.vue'\) \}/)
})

test('the sidebar Remote popover links to the screen, not to Settings', () => {
  const src = read('components/RemoteIndicator.vue')
  assert.match(src, /router\.push\(REMOTE_PATH\)/)
  assert.doesNotMatch(src, /section: 'remote'|path: '\/settings'/)
})

test('nothing of the old Settings home of Remote control is left', () => {
  for (const f of ['components/DevicesSettings.vue', 'components/remote/DeviceRelaySettings.vue', 'components/remote/RemoteControlSettings.vue']) {
    assert.equal(existsSync(new URL(f, SRC)), false, f)
  }
  const old = /DevicesSettings|DeviceRelaySettings|RemoteControlSettings|devicesTab/
  for (const f of readdirSync(SRC, { recursive: true }).map(String)) {
    if (!/\.(ts|vue)$/.test(f) || f.startsWith('lib/__tests__')) continue
    assert.doesNotMatch(read(f), old, f)
  }
  assert.ok(!SETTINGS_SECTIONS.some((s) => s.id === 'devices'))
  assert.equal(Object.hasOwn(SETTINGS_SEARCH_ROWS, 'devices'), false)
})
