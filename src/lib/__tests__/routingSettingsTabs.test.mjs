// QO-T51: Settings › Routing is split into three tabs (Configuration / Performance /
// History). All three stay mounted (v-show) so the table draft survives a tab switch;
// the page opens on Configuration and the Settings search opens the row's tab
// (source-level, like historyViewTabs.test.mjs).
// Run: node --test src/lib/__tests__/routingSettingsTabs.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const SRC = new URL('../../', import.meta.url).pathname
const read = (p) => readFileSync(SRC + p, 'utf8')
const json = (p) => JSON.parse(read(p))
const page = read('components/settings/RoutingSettings.vue')
const template = page.slice(page.indexOf('<template>'))
const count = (src, s) => src.split(s).length - 1

test('the tab bar is a keyboard-reachable tablist drawn with theme tokens', () => {
  assert.match(page, /defineModel<RoutingTab>\('tab', \{ default: 'config' \}\)/)
  assert.match(page, /export type RoutingTab = 'config' \| 'report' \| 'history'/)
  assert.match(template, /role="tablist"/)
  assert.match(template, /type="button"\s+role="tab"\s+:aria-selected="tab === id"/)
  assert.match(template, /@click="tab = id"/)
  assert.match(template, /focus-visible:ring-ring/)
  assert.match(template, /'border-primary text-foreground'/)
  assert.match(template, /text-muted-foreground hover:text-foreground/)
  assert.doesNotMatch(template, /#[0-9a-fA-F]{3,8}\b/)
})

test('the tab labels read the same as the brief in en and vi', () => {
  assert.deepEqual(json('i18n/locales/en/routing.json').tabs, { config: 'Configuration', report: 'Performance', history: 'History' })
  assert.deepEqual(json('i18n/locales/vi/routing.json').tabs, { config: 'Cấu hình', report: 'Hiệu quả', history: 'Lịch sử' })
})

test('each card sits once, in its own tab, and every tab stays mounted', () => {
  const marks = ['config', 'report', 'history'].map((id) => template.indexOf(`v-show="tab === '${id}'"`))
  assert.ok(marks.every((i) => i > 0), 'three v-show wrappers')
  assert.ok(marks[0] < marks[1] && marks[1] < marks[2], 'tabs in order')
  assert.doesNotMatch(template, /v-if="tab/)
  const config = template.slice(marks[0], marks[1])
  const report = template.slice(marks[1], marks[2])
  const history = template.slice(marks[2])
  assert.match(config, /v-for="s in SWITCHES"/)
  assert.match(config, /<RoutingPolicyTable /)
  assert.match(report, /data-settings-id="routing-report"/)
  assert.match(report, /<RoutingCostCalibration /)
  assert.match(history, /<RoutingPolicyVersions /)
  for (const s of ['<RoutingPolicyTable ', '<RoutingCostCalibration ', '<RoutingPolicyVersions ', "{{ t('routing.report.title') }}", 'v-for="s in SWITCHES"']) {
    assert.equal(count(template, s), 1, s)
  }
})

test('Settings opens Routing on Configuration, and the search opens the row tab', () => {
  const view = read('views/SettingsView.vue')
  assert.match(view, /<RoutingSettings v-if="activeSection === 'routing'" v-model:tab="routingTab" \/>/)
  assert.match(view, /const routingTab = ref<RoutingTab>\('config'\)/)
  assert.match(view, /if \(p\.section !== 'routing'\) routingTab\.value = 'config'/)
  assert.match(view, /if \(entry\.section === 'routing'\) routingTab\.value = entry\.tab as RoutingTab/)
})

test('a search the user refuses to leave for does not leave its Routing tab behind', () => {
  const view = read('views/SettingsView.vue')
  const fn = view.slice(view.indexOf('async function openSearchResult'))
  const opened = fn.indexOf('await openPlace(next)')
  const undo = fn.search(/if \(entry\.section === 'routing' && activeSection\.value !== 'routing'\) routingTab\.value = 'config'/)
  assert.ok(opened > 0, 'openSearchResult opens the place')
  assert.ok(undo > opened, 'the tab is reset after openPlace when Routing did not open')
})
