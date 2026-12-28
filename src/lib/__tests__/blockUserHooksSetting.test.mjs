// Static checks of the "Block my own hooks in Claude sessions" switch: off, a
// Claude run runs the command hooks of the user settings file
// (`runs::user_hooks`, sidecar/user-hooks.mjs). The repo has no component-mount
// tests, so the sources are read.
// Run: node --test src/lib/__tests__/blockUserHooksSetting.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { SETTINGS_SEARCH_ROWS } from '../settingsSearchRows.ts'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const KEY = 'claude_block_user_hooks'

test('the key and its "blocked" default match the backend', () => {
  const rust = read('../../../src-tauri/src/runs/user_hooks.rs')
  assert.match(rust, new RegExp(`pub const SETTING: &str = "${KEY}";`))
  assert.match(read('../../../src-tauri/src/commands/settings.rs'), new RegExp(`${KEY}: "true"\\.to_string\\(\\),`))
  assert.match(read('../../components/settings/useSettingsForm.ts'), new RegExp(`${KEY}: 'true',`))
  assert.match(read('../../stores/appSettings.ts'), new RegExp(`${KEY}: string`))
})

test('Settings › New sessions has the switch, on until turned off, and saves "false" / "true"', () => {
  const src = read('../../components/settings/SessionDefaultsSettings.vue')
  // Only "false" runs the hooks, as the backend reads it.
  assert.match(src, new RegExp(`const blockUserHooks = computed\\(\\(\\) => settings\\.value\\.${KEY}\\?\\.trim\\(\\) !== 'false'\\)`))
  assert.match(src, /<SettingsRow search-id="ai-blockUserHooks"[^>]*:hint="t\('settings\.ai\.blockUserHooksHint'\)"[\s\S]*?<ToggleSwitch[\s\S]*?:checked="blockUserHooks"/)
  assert.match(src, new RegExp(`@toggle="settings\\.${KEY} = blockUserHooks \\? 'false' : 'true'"`))
  assert.ok(SETTINGS_SEARCH_ROWS.ai.some((r) => r.id === 'ai-blockUserHooks' && r.labelKey === 'settings.ai.blockUserHooks'))
})

test('both languages say: Claude only, Codex runs its own, command hooks of the user file, they can approve, SessionStart and SessionEnd never run, next turn', () => {
  for (const [lang, words] of [
    ['en', ['Claude', 'Codex', 'command hooks', 'user settings file', 'approve', 'SessionStart and SessionEnd hooks', "session's next turn"]],
    ['vi', ['Claude', 'Codex', 'hook dạng lệnh', 'file cài đặt người dùng', 'duyệt', 'hook SessionStart và SessionEnd', 'lượt kế tiếp']],
  ]) {
    const ai = JSON.parse(read(`../../i18n/locales/${lang}/settings.json`)).ai
    assert.ok(ai.blockUserHooks.includes('Claude'), lang)
    for (const word of words) assert.ok(ai.blockUserHooksHint.includes(word), `${lang}: ${word}`)
  }
})
