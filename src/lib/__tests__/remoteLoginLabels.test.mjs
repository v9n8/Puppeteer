// Structural checks for the password sign-in UI: the "login slot taken" line in
// Settings, the new refusal messages on both sign-in screens, and labels that
// must not promise a fixed lockout (the Host backoff now grows up to an hour).
// Run: node --test src/lib/__tests__/remoteLoginLabels.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const locale = (lang, ns) => JSON.parse(read(`../../i18n/locales/${lang}/${ns}.json`))

test('Settings shows the login-slot-taken line only while the agent runs and the relay refused the listen', () => {
  const vue = read('../../components/remote/DeviceRelaySettings.vue')
  assert.match(vue, /v-if="status\?\.running && status\.login_slot_taken"[^>]*>\s*\{\{ t\('remote\.settings\.loginSlotTaken'\) \}\}/)
  for (const lang of ['en', 'vi']) {
    assert.ok(locale(lang, 'remote').settings.loginSlotTaken, `${lang} has the line`)
  }
  const store = read('../../stores/remoteControl.ts')
  assert.match(store, /login_slot_taken: boolean/)
})

test('both sign-in screens explain a host mismatch and an outdated host', () => {
  const web = read('../../controller/components/LinkEntryView.vue')
  assert.match(web, /case 'host_mismatch':\s*return t\('controller\.link\.loginHostMismatch'\)/)
  assert.match(web, /case 'host_outdated':\s*return t\('controller\.link\.loginHostOutdated'\)/)
  const desk = read('../../components/remote/RemoteDesktopLogin.vue')
  assert.match(desk, /case 'host_mismatch':\s*return t\('remote\.desktop\.login\.hostMismatch'\)/)
  assert.match(desk, /case 'host_outdated':\s*return t\('remote\.desktop\.login\.hostOutdated'\)/)
})

test('no sign-in label promises a fixed few-minute lockout', () => {
  const fixed = /5 minutes|few minutes|5 phút|vài phút/i
  for (const lang of ['en', 'vi']) {
    const link = locale(lang, 'controller').link
    const login = locale(lang, 'remote').desktop.login
    for (const [key, text] of [
      ['controller.link.passwordHint', link.passwordHint],
      ['controller.link.loginWrongPassword', link.loginWrongPassword],
      ['remote.desktop.login.wrongPassword', login.wrongPassword],
    ]) {
      assert.ok(text, `${lang} ${key} exists`)
      assert.doesNotMatch(text, fixed, `${lang} ${key}`)
    }
  }
})

test('the legacy-salt hint says it is now off by default', () => {
  assert.match(locale('en', 'remote').settings.legacySaltHint, /off by default/)
  assert.match(locale('vi', 'remote').settings.legacySaltHint, /mặc định tắt/)
})
