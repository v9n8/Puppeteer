// Static checks of the "Suggested next prompt" switch (AF-06): a watched Claude
// run asks for no next-prompt suggestion while it is off (`runs::verify_on_stop`).
// The repo has no component-mount tests, so the sources are read.
// Run: node --test src/lib/__tests__/promptSuggestionsSetting.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { SETTINGS_SEARCH_ROWS } from '../settingsSearchRows.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const KEY = 'claude_prompt_suggestions'

test('the key, its "on" default and its backup entry match the backend', () => {
  const rust = read('../../../src-tauri/src/runs/verify_on_stop.rs')
  assert.match(rust, new RegExp(`pub const SUGGESTIONS_SETTING: &str = "${KEY}";`))
  const settings = read('../../../src-tauri/src/commands/settings.rs')
  assert.match(settings, new RegExp(`${KEY}: "true"\\.to_string\\(\\),`))
  const portable = settings.slice(settings.indexOf('PORTABLE_SETTING_KEYS'))
  assert.match(portable.slice(0, portable.indexOf('];')), new RegExp(`"${KEY}",`))
  assert.match(read('../../components/settings/useSettingsForm.ts'), new RegExp(`${KEY}: 'true',`))
  assert.match(read('../../stores/appSettings.ts'), new RegExp(`${KEY}: string`))
})

test('Settings › New sessions has the switch, on unless the row is "false"', () => {
  const src = read('../../components/settings/SessionDefaultsSettings.vue')
  assert.match(src, new RegExp(`const promptSuggestions = computed\\(\\(\\) => settings\\.value\\.${KEY}\\?\\.trim\\(\\) !== 'false'\\)`))
  assert.match(src, /<SettingsRow search-id="ai-promptSuggestions"[^>]*:hint="t\('settings\.ai\.promptSuggestionsHint'\)"[\s\S]*?<ToggleSwitch[\s\S]*?:checked="promptSuggestions"/)
  assert.match(src, new RegExp(`@toggle="settings\\.${KEY} = promptSuggestions \\? 'false' : 'true'"`))
  assert.ok(SETTINGS_SEARCH_ROWS.ai.some((r) => r.id === 'ai-promptSuggestions' && r.labelKey === 'settings.ai.promptSuggestions'))
})

test('both languages label the switch and say what it costs', () => {
  for (const lang of ['en', 'vi']) {
    const ai = JSON.parse(read(`../../i18n/locales/${lang}/settings.json`)).ai
    assert.ok(ai.promptSuggestions?.trim(), lang)
    assert.ok(ai.promptSuggestionsHint?.trim(), lang)
  }
})
