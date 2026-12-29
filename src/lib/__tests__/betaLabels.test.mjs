// BT-03: which screens and Settings sections carry the Beta badge, and that the
// badge is one shared component. node cannot load lib/navigation.ts (it pulls in
// Vue and featureGate), so the flags there are read from the source.
// Run: node --test src/lib/__tests__/betaLabels.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { SETTINGS_SECTIONS, sectionBeta } from '../settingsSections.ts'

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const json = (path) => JSON.parse(read(path))

test('NAV_ROUTES: exactly Schedules, Calendar, Threads and Servers are beta', () => {
  const beta = read('lib/navigation.ts')
    .split('\n')
    .filter((l) => /^\s*\{ path: '/.test(l) && /\bbeta: true\b/.test(l))
    .map((l) => l.match(/path: '([^']+)'/)[1])
  assert.deepEqual(beta.sort(), ['/calendar', '/schedules', '/servers', '/slack'])
})

test('SETTINGS_SECTIONS: only Channels, Inbox API and Devices carry a beta mark', () => {
  const marks = Object.fromEntries(SETTINGS_SECTIONS.map((s) => [s.id, sectionBeta(s.id)]).filter(([, b]) => b))
  assert.deepEqual(marks, { channels: true, inbox: true, devices: 'remote' })
  for (const s of SETTINGS_SECTIONS) {
    if (!(s.id in marks)) assert.equal(sectionBeta(s.id), undefined, s.id)
  }
})

test('the sidebar passes the flag down and the rail tip names Beta', () => {
  assert.match(read('components/app/AppSidebar.vue'), /beta: r\.beta/)
  assert.match(read('components/app/AppSidebar.vue'), /:beta="item\.beta"/)
  const item = read('components/app/SidebarNavItem.vue')
  assert.match(item, /<BetaBadge v-if="beta"/)
  assert.match(item, /t\('common\.beta\.badge'\)/)
  assert.match(item, /aria-describedby/)
})

test('the rail marks a beta row with a themed dot in both the button and the link branch', () => {
  const item = read('components/app/SidebarNavItem.vue')
  const dots = item.match(/v-if="beta && compact"[^>]*bg-warning/g) ?? []
  assert.equal(dots.length, 2)
  assert.match(item, /absolute bottom-1 right-1/)
})

test('BetaBadge: InfoTip trigger slot, no title, no click handler, no fixed colours, strings from i18n', () => {
  const src = read('components/ui/BetaBadge.vue')
  assert.match(src, /<InfoTip\b/)
  assert.match(src, /<template #trigger=/)
  assert.doesNotMatch(src, /\btitle=|@click|<button|<a\b/)
  assert.doesNotMatch(src, /#[0-9a-f]{3,8}\b|rgb\(|hsl\(/i)
  // Inside a link or button (descId) the badge is not a focus stop of its own.
  const [inLink, standalone] = src.split('<Badge').slice(1)
  assert.doesNotMatch(inLink, /tabindex|role=/)
  assert.match(standalone, /tabindex="0"[^>]*role="img"|role="img"[^>]*tabindex="0"/s)
  assert.match(standalone, /aria-describedby/)
})

test('Settings nav: the badge id is derived once, outside the v-for, and the row points at it', () => {
  const src = read('views/SettingsView.vue')
  assert.match(src, /const betaIdBase = useId\(\)/)
  assert.match(src, /:aria-describedby="sectionBeta\(s\.id\) \? betaDescId\(s\.id\) : undefined"/)
  assert.match(src, /sectionBeta\(s\.id\) === 'remote' \? t\('settings\.devicesBeta\.notice'\)/)
})

test('Settings nav reads the flag, not the section id', () => {
  const src = read('views/SettingsView.vue')
  assert.match(src, /sectionBeta\(s\.id\)/)
  assert.doesNotMatch(src, /s\.id === 'devices'/)
})

test('every beta screen and section head renders BetaBadge', () => {
  for (const f of [
    'views/SchedulesView.vue', 'views/CalendarView.vue', 'views/SlackView.vue',
    'views/SlackThreadsWindow.vue', 'views/ServersView.vue',
    'components/settings/ChannelsSettings.vue', 'components/InboxApiSettings.vue',
  ]) {
    assert.match(read(f), /<BetaBadge\b/, f)
  }
})

test('BetaBadge is rendered by exactly the known files, so no other item gains one silently', () => {
  const dir = new URL('../../', import.meta.url)
  const found = readdirSync(dir, { recursive: true })
    .map(String)
    .filter((f) => f.endsWith('.vue') && readFileSync(new URL(f, dir), 'utf8').includes('<BetaBadge'))
    .sort()
  assert.deepEqual(found, [
    'components/FeaturesSettings.vue', 'components/InboxApiSettings.vue', 'components/RemoteIndicator.vue',
    'components/app/SidebarNavItem.vue', 'components/settings/ChannelsSettings.vue',
    'views/CalendarView.vue', 'views/SchedulesView.vue', 'views/ServersView.vue', 'views/SettingsView.vue',
    'views/SlackThreadsWindow.vue', 'views/SlackView.vue',
  ])
})

test('the old title-only Remote badges use BetaBadge with the Remote notice', () => {
  for (const f of ['components/FeaturesSettings.vue', 'components/RemoteIndicator.vue']) {
    const src = read(f)
    assert.match(src, /<BetaBadge\b[^>]*settings\.devicesBeta\.notice/, f)
    assert.doesNotMatch(src, /:title="t\('settings\.devicesBeta\.notice'\)"/, f)
  }
})

test('no template keeps a title-only Remote notice or a hardcoded "Beta" label', () => {
  const dir = new URL('../../', import.meta.url)
  for (const f of readdirSync(dir, { recursive: true })) {
    if (!String(f).endsWith('.vue')) continue
    const src = readFileSync(new URL(String(f), dir), 'utf8')
    assert.doesNotMatch(src, /:title="t\('settings\.devicesBeta\.notice'\)"/, String(f))
    assert.doesNotMatch(src, />\s*Beta\s*</, String(f))
  }
})

test('no beta mark in the palette or the Settings search (BT-03 scope)', () => {
  assert.doesNotMatch(read('composables/usePaletteItems.ts'), /beta/i)
  assert.doesNotMatch(read('lib/settingsSearch.ts'), /beta/i)
})

test('beta strings exist in en and vi, one shared tip', () => {
  const en = json('i18n/locales/en/common.json').beta
  const vi = json('i18n/locales/vi/common.json').beta
  assert.equal(en.badge, 'Beta')
  assert.equal(en.tip, 'Experimental: not fully optimized or tested yet. It will keep improving in upcoming releases.')
  assert.equal(vi.badge, 'Beta')
  assert.equal(vi.tip, 'Tính năng đang thử nghiệm: chưa được tối ưu và test đầy đủ. Sẽ tiếp tục được phát triển trong thời gian tới.')
})
