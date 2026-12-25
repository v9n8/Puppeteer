// Unit tests for lib/hooksOffPanel.ts (what the "Hooks off" chip's popup says,
// full or partial notice, the setting's state and where its button goes).
// Run: node --test src/lib/__tests__/hooksOffPanel.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  BLOCK_USER_HOOKS_ROW, hooksOffPanelKeys, hooksOffSettingsLocation, hooksOffSettingsPlace, hooksOffStateKey,
  hooksOffStatePending, userHooksBlocked,
} from '../hooksOffPanel.ts'
import { settingsHref, settingsLocation, settingsPlaceFromRoute } from '../settingsSections.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const P = 'run.infoBar.hooksOff'

test('the full notice says what is off, why and what still runs', () => {
  assert.deepEqual(hooksOffPanelKeys('full'), [`${P}.full.what`, `${P}.full.why`, `${P}.full.runs`])
})

test('the partial notice names the kinds still off, why and what runs', () => {
  assert.deepEqual(hooksOffPanelKeys('partial'), [`${P}.partial.what`, `${P}.partial.why`, `${P}.partial.runs`])
})

test('the setting blocks the hooks unless it is "false", as the backend reads it', () => {
  for (const v of [undefined, null, 'true', '', 'no', 'False ']) assert.equal(userHooksBlocked(v), true, String(v))
  for (const v of ['false', ' false ']) assert.equal(userHooksBlocked(v), false, v)
  assert.equal(hooksOffStateKey(true), `${P}.stateBlocked`)
  assert.equal(hooksOffStateKey(false), `${P}.stateAllowed`)
})

test('the pending line shows only when the saved setting disagrees with the notice the session shows', () => {
  // The setting is read at spawn: the full notice means blocked, the partial one allowed.
  assert.equal(hooksOffStatePending('full', true), false)
  assert.equal(hooksOffStatePending('partial', false), false)
  assert.equal(hooksOffStatePending('full', false), true)
  assert.equal(hooksOffStatePending('partial', true), true)
})

test('the state lines carry no next-turn caveat; the pending line says it', () => {
  for (const lang of ['en', 'vi']) {
    const hooksOff = JSON.parse(read(`../../i18n/locales/${lang}/run.json`)).infoBar.hooksOff
    assert.doesNotMatch(hooksOff.stateAllowed, /\(/, lang)
  }
})

test('the button opens Settings › New sessions on the switch row', () => {
  assert.equal(BLOCK_USER_HOOKS_ROW, 'ai-blockUserHooks')
  assert.deepEqual(hooksOffSettingsPlace(), { section: 'ai', row: 'ai-blockUserHooks' })
  assert.equal(settingsHref(settingsLocation(hooksOffSettingsPlace())), '/settings/ai?row=ai-blockUserHooks')
  // The row the link names is the switch HK-01 added.
  assert.match(read('../../components/settings/SessionDefaultsSettings.vue'), new RegExp(`<SettingsRow search-id="${BLOCK_USER_HOOKS_ROW}"`))
})

// A push of the route Settings already shows is a duplicate navigation: the row would not light again.
test('each open is a new route to the same place, so a second click lights the row again', () => {
  const first = hooksOffSettingsLocation(1000)
  const second = hooksOffSettingsLocation(1001)
  assert.deepEqual(first, { path: '/settings/ai', query: { at: '1000', row: 'ai-blockUserHooks' } })
  assert.notEqual(settingsHref(first), settingsHref(second))
  // `at` is never read back, whatever it holds: the place (main window or Settings window) is the row's.
  for (const query of [first.query, second.query, { row: BLOCK_USER_HOOKS_ROW, at: '"]x' }, { row: BLOCK_USER_HOOKS_ROW, at: ['1', '2'] }]) {
    assert.deepEqual(settingsPlaceFromRoute({ section: 'ai' }, query), hooksOffSettingsPlace())
  }
})

test('every text of the popup exists in en and vi', () => {
  const keys = [
    ...hooksOffPanelKeys('full'), ...hooksOffPanelKeys('partial'), hooksOffStateKey(true), hooksOffStateKey(false),
    `${P}.statePending`, `${P}.heading`, `${P}.partialHeading`, `${P}.openSettings`, `${P}.label`, `${P}.partialLabel`,
  ]
  for (const lang of ['en', 'vi']) {
    const run = { run: JSON.parse(read(`../../i18n/locales/${lang}/run.json`)) }
    for (const key of keys) {
      const value = key.split('.').reduce((o, k) => o?.[k], run)
      assert.equal(typeof value, 'string', `${lang}: ${key}`)
      assert.ok(value.trim(), `${lang}: ${key}`)
    }
  }
})

// The repo has no component-mount tests (see verifyOnStopSetting.test.mjs), so the sources are read.
test('Settings lights the ?row= row once its section shows, in the main window and in its own window', () => {
  const view = read('../../views/SettingsView.vue')
  // A new query (`at`) parses into a new place object, so the watch fires again.
  assert.match(view, /settingsPlaceFromRoute\(route\.params, route\.query\)/)
  assert.match(view, /watch\(\s*\[place, loading\]/)
  assert.match(view, /if \(busy \|\| !p\.row \|\| p === revealedPlace\) return/)
  assert.match(view, /revealSettingsRow\(p\.row\)/)
  // The window's listener re-checks the payload and must keep the row.
  assert.match(read('../../views/SettingsWindow.vue'), /row: p\.row,/)
})

test('the chip is a menu button whose name is its label, and its popup links to the row', () => {
  const chip = read('../../components/sessions/SessionHooksOffChip.vue')
  assert.match(chip, /<DropdownMenu v-if="shown"/)
  assert.match(chip, /<button\s+type="button"\s+:class="INFO_CHIP"\s+aria-haspopup="menu"\s+:aria-expanded="open"\s*>/)
  // One announcement: the text lives in the popup, not in a tooltip.
  for (const gone of [':title=', ':aria-label=', 'role="note"', 'hooksOff.title', 'hooksOff.partialTitle']) {
    assert.ok(!chip.includes(gone), gone)
  }
  assert.match(chip, /v-for="key in hooksOffPanelKeys\(seenKind\)"/)
  assert.match(chip, /userHooksBlocked\(appSettings\.settings\?\.claude_block_user_hooks\)/)
  assert.match(chip, /hooksOffStateKey\(blocked\.value\)/)
  assert.match(chip, /<p v-if="statePending" class="m-0 text-2xs text-muted-foreground">\{\{ t\('run\.infoBar\.hooksOff\.statePending'\) \}\}<\/p>/)
  assert.match(chip, /hooksOffStatePending\(seenKind\.value, blocked\.value\)/)
  assert.match(chip, /<DropdownItem variant="primary" @click="openSettings">/)
  assert.match(chip, /router\.push\(hooksOffSettingsLocation\(Date\.now\(\)\)\)/)
  // Theme tokens only.
  assert.doesNotMatch(chip, /#[0-9a-fA-F]{3,8}\b|rgba?\(/)
})

test('the removed tooltip texts are gone from both languages', () => {
  for (const lang of ['en', 'vi']) {
    const hooksOff = JSON.parse(read(`../../i18n/locales/${lang}/run.json`)).infoBar.hooksOff
    assert.equal(hooksOff.title, undefined, lang)
    assert.equal(hooksOff.partialTitle, undefined, lang)
  }
})
