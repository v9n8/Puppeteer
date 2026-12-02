// Static checks of the "Check before done" switch (UX-105): a watched Claude
// run opts into the verify-on-stop hook (`runs::verify_on_stop`). The repo has
// no component-mount tests, so the sources are read.
// Run: node --test src/lib/__tests__/verifyOnStopSetting.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { SETTINGS_SEARCH_ROWS } from '../settingsSearchRows.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const KEY = 'claude_verify_on_stop_watched'

test('the key and its "off" default match the backend', () => {
  const rust = read('../../../src-tauri/src/runs/verify_on_stop.rs')
  assert.match(rust, new RegExp(`pub const SETTING: &str = "${KEY}";`))
  assert.match(read('../../../src-tauri/src/commands/settings.rs'), new RegExp(`${KEY}: "false"\\.to_string\\(\\),`))
  assert.match(read('../../components/settings/useSettingsForm.ts'), new RegExp(`${KEY}: 'false',`))
})

test('Settings › New sessions has the switch and saves "true" / "false"', () => {
  const src = read('../../components/settings/SessionDefaultsSettings.vue')
  assert.match(src, new RegExp(`const verifyOnStop = computed\\(\\(\\) => settings\\.value\\.${KEY} === 'true'\\)`))
  assert.match(src, /<SettingsRow search-id="ai-verifyOnStop"[^>]*:hint="t\('settings\.ai\.verifyOnStopHint'\)"[\s\S]*?<ToggleSwitch[\s\S]*?:checked="verifyOnStop"/)
  assert.match(src, new RegExp(`@toggle="settings\\.${KEY} = verifyOnStop \\? 'false' : 'true'"`))
  assert.ok(SETTINGS_SEARCH_ROWS.ai.some((r) => r.id === 'ai-verifyOnStop' && r.labelKey === 'settings.ai.verifyOnStop'))
})

test('both languages say it is Claude only and costs at most one round', () => {
  for (const [lang, claudeOnly, oneRound] of [
    ['en', 'Claude only', 'at most one more round'],
    ['vi', 'chỉ Claude', 'tối đa một vòng'],
  ]) {
    const ai = JSON.parse(read(`../../i18n/locales/${lang}/settings.json`)).ai
    assert.ok(ai.verifyOnStop.includes(claudeOnly), lang)
    assert.ok(ai.verifyOnStopHint.includes(oneRound), lang)
  }
})
