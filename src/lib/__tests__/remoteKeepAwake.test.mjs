// Unit tests for lib/remoteKeepAwake.ts (Remote Control → "keep the computer awake").
// Run: node --test src/lib/__tests__/remoteKeepAwake.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { KEEP_AWAKE_SETTING } from '../remoteKeepAwake.ts'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

test('the setting key matches remote::KEY_KEEP_AWAKE', () => {
  const rust = read('../../../src-tauri/src/remote/mod.rs')
  assert.match(rust, new RegExp(`pub const KEY_KEEP_AWAKE: &str = "${KEEP_AWAKE_SETTING}";`))
})

test('the keep-awake row renders the switch from the status and saves through the store', () => {
  const vue = read('../../components/remote/RemoteKeepAwakeRow.vue')
  assert.match(vue, /store\.status\?\.keep_awake \?\? false/)
  assert.match(vue, /store\.setKeepAwake\(/)
  assert.match(vue, /:label="t\('remote\.settingsTab\.computer\.keepAwake'\)"/)
  // Shown on Overview (This computer) and in Settings › Computer.
  assert.match(read('../../components/remote/RemoteComputerCard.vue'), /<RemoteKeepAwakeRow \/>/)
  assert.match(read('../../components/remote/RemoteSettingsTab.vue'), /<RemoteKeepAwakeRow \/>/)
  const store = read('../../stores/remoteControl.ts')
  assert.match(store, /invoke\('update_setting', \{ key: KEEP_AWAKE_SETTING, value: String\(on\) \}\)/)
})

test('the label and hint exist in en and vi and never say "Mac"', () => {
  for (const lang of ['en', 'vi']) {
    const s = JSON.parse(read(`../../i18n/locales/${lang}/remote.json`)).settingsTab.computer
    for (const key of ['keepAwake', 'keepAwakeHint']) {
      assert.ok(s[key]?.trim(), `${lang}: remote.settingsTab.computer.${key}`)
      assert.doesNotMatch(s[key], /\bMac\b/, `${lang}: remote.settingsTab.computer.${key}`)
    }
  }
})

test('a paired phone cannot read or write the switch', () => {
  for (const file of ['command.rs', 'handler.rs']) {
    const rust = read(`../../../src-tauri/src/remote/${file}`)
    assert.doesNotMatch(rust, /KEY_KEEP_AWAKE|remote_keep_awake/, file)
  }
})
