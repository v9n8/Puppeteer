// Unit tests for lib/settingsFollow.ts (an open Settings form follows a setting
// saved elsewhere, unless the user has an unsaved edit of it).
// Run: node --test src/lib/__tests__/settingsFollow.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { followedSetting, isUnsavedEdit, normalizeFormSetting, settingsToFollow } from '../settingsFollow.ts'

test('a value saved elsewhere is taken when the form shows the saved one', () => {
  assert.equal(followedSetting('week_start', 'sunday', 'monday', 'monday'), 'sunday')
  assert.equal(followedSetting('default_style', '', 'concise', 'concise'), '')
})

test('an unsaved edit of the key keeps the user value', () => {
  assert.equal(followedSetting('theme', 'dark', 'light', 'system'), undefined)
})

test('isUnsavedEdit compares as strings', () => {
  assert.equal(isUnsavedEdit('codex', 'claude'), true)
  assert.equal(isUnsavedEdit('codex', 'codex'), false)
  assert.equal(isUnsavedEdit(3, '3'), false)
})

test('a store value equal to the saved one changes nothing', () => {
  assert.equal(followedSetting('theme', 'dark', 'dark', 'dark'), undefined)
  // Even with an unsaved edit: the store did not move.
  assert.equal(followedSetting('theme', 'dark', 'light', 'dark'), undefined)
})

test('a key missing from the store, or not a string, is left alone', () => {
  assert.equal(followedSetting('claude_fallback_model', undefined, 'sonnet', 'sonnet'), undefined)
  assert.equal(followedSetting('theme', null, 'dark', 'dark'), undefined)
})

test('the store value is normalized like a load before the comparison', () => {
  // A blank policy shows as 'ask': nothing to follow when 'ask' is saved.
  assert.equal(followedSetting('quit_background_policy', '', 'ask', 'ask'), undefined)
  // Any non-Sunday value reads as Monday.
  assert.equal(followedSetting('week_start', 'garbage', 'monday', 'monday'), undefined)
  assert.equal(followedSetting('week_start', 'garbage', 'sunday', 'sunday'), 'monday')
  // A removed palette shows as the one that replaced it.
  assert.equal(followedSetting('color_theme', 'macos', 'ocean', 'ocean'), undefined)
  assert.equal(followedSetting('color_theme', 'tahoe', 'nord', 'nord'), 'ocean')
  assert.equal(followedSetting('color_theme', 'no-such-palette', 'ocean', 'ocean'), 'default')
})

test('normalizeFormSetting leaves other keys as they are', () => {
  assert.equal(normalizeFormSetting('quit_background_policy', 'stop_all'), 'stop_all')
  assert.equal(normalizeFormSetting('extra_args', ''), '')
  assert.equal(normalizeFormSetting('week_start', 'sunday'), 'sunday')
})

test('settingsToFollow returns only the keys to take', () => {
  const lastSaved = { theme: 'light', language: 'en', week_start: 'monday', extra_args: '' }
  const shown = { ...lastSaved, language: 'vi' } // unsaved edit
  const stored = { theme: 'dark', language: 'ja', week_start: 'monday', extra_args: '', palette_config: '{}' }
  assert.deepEqual(settingsToFollow(stored, shown, lastSaved), { theme: 'dark' })
})

test('settingsToFollow with no store yet takes nothing', () => {
  assert.deepEqual(settingsToFollow(null, { theme: 'dark' }, { theme: 'dark' }), {})
  assert.deepEqual(settingsToFollow(undefined, { theme: 'dark' }, { theme: 'dark' }), {})
})

test('the Settings form follows the shared store without saving what it took', () => {
  // Static check: the repo has no component-mount tests.
  const form = readFileSync(new URL('../../components/settings/useSettingsForm.ts', import.meta.url), 'utf8')
  // The store's `settings:changed` listener starts with its first load.
  const load = form.match(/async function load\(\) \{([\s\S]*?)\n  \}/)
  assert.ok(load, 'load() not found')
  assert.match(load[1], /appSettings\.ensureLoaded\(\)/)
  const follow = form.match(/watch\(\(\) => appSettings\.settings, \(stored\) => \{([\s\S]*?)\n  \}\)/)
  assert.ok(follow, 'store watcher not found')
  assert.match(follow[1], /settingsToFollow\(/)
  // Into lastSaved as well: the auto-save diffs against it, so a followed value is never written back.
  assert.match(follow[1], /Object\.assign\(lastSaved, followed\)/)
  assert.match(follow[1], /Object\.assign\(settings\.value, followed\)/)
})

const source = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

test('the shared store keeps the newest read when reads answer out of order', () => {
  // Static check: the store needs Tauri and Pinia.
  const refresh = source('../../stores/appSettings.ts').match(/async function refresh\(\) \{([\s\S]*?)\n  \}/)
  assert.ok(refresh, 'refresh() not found')
  const body = refresh[1]
  const numbered = body.indexOf('const read = ++readsStarted')
  const answered = body.indexOf("await invoke<AppSettings>('get_settings')")
  const dropOlder = body.indexOf('if (read < settingsRead.value) return')
  const applied = body.indexOf('settings.value = next')
  assert.ok(numbered >= 0 && numbered < answered, 'the read is not numbered before it is sent')
  assert.ok(answered < dropOlder && dropOlder < applied, 'an older answer can overwrite a newer one')
})

test('the Settings form skips a store read started before its own read or save answered', () => {
  const form = source('../../components/settings/useSettingsForm.ts')
  const load = form.match(/async function load\(\) \{([\s\S]*?)\n  \}/)[1]
  assert.ok(load.indexOf('readFence = appSettings.readCount()') > load.indexOf("invoke<AppSettings>('get_settings')"))
  const persist = form.match(/async function persistChanges\(\) \{([\s\S]*?)\n  \}/)[1]
  const saved = persist.indexOf("await invoke('update_setting'")
  const fenced = persist.indexOf('readFence = appSettings.readCount()')
  // After the write answered: a read started later sees it.
  assert.ok(saved >= 0 && saved < fenced)
  // A skipped read is not lost: the save refreshes the store afterwards.
  assert.ok(persist.indexOf('appSettings.refresh()') > fenced)
  const follow = form.match(/watch\(\(\) => appSettings\.settings, \(stored\) => \{([\s\S]*?)\n  \}\)/)[1]
  assert.match(follow, /appSettings\.settingsRead <= readFence\) return/)
})

test('a followed translate engine does not reset the translate model', () => {
  // Only a user switch resets it: a reset after a followed engine would save '' over the controller's model.
  const vue = source('../../components/settings/TranslateSettings.vue')
  const watcher = vue.match(/watch\(\s*\(\) => settings\.value\.translate_engine,([\s\S]*?)\n\)/)
  assert.ok(watcher, 'translate engine watcher not found')
  const guard = watcher[1].indexOf("if (!isUnsaved('translate_engine')) return")
  assert.ok(guard >= 0 && guard < watcher[1].indexOf("settings.value.translate_model = ''"))
})
