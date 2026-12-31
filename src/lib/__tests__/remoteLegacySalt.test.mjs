// Unit tests for lib/remoteLegacySalt.ts (Remote control › Settings › Security, "accept old controller pages").
// Run: node --test src/lib/__tests__/remoteLegacySalt.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { LEGACY_SALT_SETTING, legacySaltSwitch } from '../remoteLegacySalt.ts'

test('the setting key matches login::LEGACY_SETTING', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/remote/login.rs', import.meta.url), 'utf8')
  assert.match(rust, new RegExp(`pub const LEGACY_SETTING: &str = "${LEGACY_SALT_SETTING}";`))
})

test('with a Host salt the switch shows the stored choice and can be flipped', () => {
  assert.deepEqual(legacySaltSwitch({ has_login_salt: true, login_legacy_salt: true }), { checked: true, disabled: false })
  assert.deepEqual(legacySaltSwitch({ has_login_salt: true, login_legacy_salt: false }), { checked: false, disabled: false })
})

test('without a Host salt the Host keeps the legacy salt, so the switch shows on and is disabled', () => {
  assert.deepEqual(legacySaltSwitch({ has_login_salt: false, login_legacy_salt: false }), { checked: true, disabled: true })
  assert.deepEqual(legacySaltSwitch({ has_login_salt: false, login_legacy_salt: true }), { checked: true, disabled: true })
  assert.deepEqual(legacySaltSwitch(null), { checked: true, disabled: true })
})

test('Settings › Security renders the switch from the helper, only once this computer has its own salt', () => {
  const vue = readFileSync(new URL('../../components/remote/RemoteSecuritySettings.vue', import.meta.url), 'utf8')
  assert.match(vue, /legacySaltSwitch\(store\.status\)/)
  assert.match(vue, /v-if="status\?\.has_login_salt"/)
  assert.match(vue, /:label="t\('remote\.settingsTab\.security\.legacySalt'\)"/)
})
