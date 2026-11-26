// Unit tests for lib/remoteLegacySalt.ts (Settings → Devices, "accept old controller pages").
// Run: node --test src/lib/__tests__/remoteLegacySalt.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { LEGACY_SALT_SETTING, legacySaltSwitch } from '../remoteLegacySalt.ts'

test('the setting key matches login::LEGACY_SETTING and stays local-only (remote_ prefix)', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/remote/login.rs', import.meta.url), 'utf8')
  assert.match(rust, new RegExp(`pub const LEGACY_SETTING: &str = "${LEGACY_SALT_SETTING}";`))
  assert.ok(LEGACY_SALT_SETTING.startsWith('remote_'))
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

test('the Devices card renders the switch from the helper, with the no-salt hint', () => {
  const vue = readFileSync(new URL('../../components/remote/DeviceRelaySettings.vue', import.meta.url), 'utf8')
  assert.match(vue, /legacySaltSwitch\(store\.status\)/)
  assert.match(vue, /search-id="devices-legacyLoginSalt"/)
  assert.match(vue, /remote\.settings\.legacySaltNoSalt/)
})
