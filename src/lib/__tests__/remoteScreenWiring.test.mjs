// Source checks of the Remote control screen (views/RemoteView.vue and its parts in
// components/remote/): accessibility, one primary button per state, secrets kept out of
// toasts and logs, theme tokens only, file size. The repo has no component-mount tests.
// Run: node --test src/lib/__tests__/remoteScreenWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, statSync } from 'node:fs'
import { backendErrorText } from '../backendError.ts'

const SRC = new URL('../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, SRC), 'utf8')
const json = (path) => JSON.parse(read(path))

const PARTS = [
  'Intro', 'Setup', 'SetupRelay', 'SetupComputer', 'Overview', 'PhoneCard', 'ComputerCard', 'KeepAwakeRow',
  'SettingsTab', 'ConnectionSettings', 'SecuritySettings', 'DangerZone',
].map((p) => `components/remote/Remote${p}.vue`)
const FILES = ['views/RemoteView.vue', ...PARTS, 'lib/remoteScreen.ts', 'lib/remoteSetup.ts']
const VUE = FILES.filter((f) => f.endsWith('.vue'))

test('RemoteView: named, not kept alive, status feed started and stopped with the view', () => {
  const src = read('views/RemoteView.vue')
  assert.match(src, /defineOptions\(\{ name: 'RemoteView' \}\)/)
  assert.match(src, /stopWatch = store\.watchStatus\(\)/)
  assert.match(src, /onBeforeUnmount\(\(\) => stopWatch\?\.\(\)\)/)
  const cached = read('App.vue').match(/const CACHED_VIEWS = \[([^\]]*)\]/)[1]
  assert.doesNotMatch(cached, /RemoteView/)
})

test('RemoteView: the tabs follow the shared tablist pattern', () => {
  const src = read('views/RemoteView.vue')
  for (const re of [/role="tablist"/, /@keydown="onTablistKeydown"/, /role="tab"/, /role="tabpanel"/, /:tabindex="tab === x\.id \? 0 : -1"/,
    /:aria-selected="tab === x\.id"/, /:aria-controls=/, /:aria-label="t\('remote\.page\.tablistLabel'\)"/]) {
    assert.match(src, re)
  }
  assert.match(src, /import \{ onTablistKeydown \} from '@\/lib\/tablistKeys'/)
  // The chip is words; its colour only repeats them.
  assert.match(src, /<Badge v-if="inUse" :tone="chip\.tone">\{\{ t\(chip\.key\) \}\}<\/Badge>/)
})

test('setup stepper marks the current step and says which steps are done', () => {
  const src = read('components/remote/RemoteSetup.vue')
  assert.match(src, /:aria-current="s\.n === step \? 'step' : undefined"/)
  assert.match(src, /<Check v-if="s\.n < step" aria-hidden="true"/)
  assert.match(src, /remote\.setup\.stepper\.done/)
})

test('pairing in setup reads the paired phone before leaving, so no second link is made', () => {
  const src = read('components/remote/RemoteSetup.vue')
  const onPaired = src.slice(src.indexOf('async function onPaired'))
  assert.ok(onPaired.indexOf('store.refreshStatus()') < onPaired.indexOf("emit('done')"))
})

test('every switch has a name and every icon button a title and a label', () => {
  for (const f of VUE) {
    const src = read(f)
    for (const m of src.match(/<ToggleSwitch[^>]*>/g) ?? []) assert.match(m, /:label="/, f)
    for (const m of src.match(/<Button[^>]*size="icon[^>]*>/g) ?? []) {
      assert.match(m, /:title="/, f)
      assert.match(m, /:aria-label="/, f)
    }
  }
})

test('one primary button per state: every other button names its variant', () => {
  const primaries = (f) => (read(f).match(/<Button\b[^>]*>/g) ?? []).filter((b) => !/\bvariant="/.test(b)).length
  const expected = {
    'components/remote/RemoteIntro.vue': 1, // Start setup
    'components/remote/RemoteSetupRelay.vue': 1, // Check and continue
    'components/remote/RemoteSetupComputer.vue': 1, // Continue
    'components/remote/RemoteOverview.vue': 1, // Turn back on, only while paused
  }
  for (const f of VUE) assert.equal(primaries(f), expected[f] ?? 0, f)
  assert.match(read('components/remote/RemoteOverview.vue'), /<Banner v-if="paused"[\s\S]*?<Button size="sm"/)
})

test('secrets: no console, token and password fields cleared after a save, never in a toast or a message', () => {
  for (const f of FILES) {
    const src = read(f)
    assert.doesNotMatch(src, /console\./, f)
    assert.doesNotMatch(src, /(toast[\w.]*|logIgnored|t)\([^)]*(token|password)\.value/, f)
  }
  for (const [f, field] of [['RemoteSetupRelay', 'token'], ['RemoteConnectionSettings', 'token'],
    ['RemoteSetupComputer', 'password'], ['RemoteSecuritySettings', 'password']]) {
    const src = read(`components/remote/${f}.vue`)
    assert.match(src, new RegExp(`${field}\\.value = ''`), f)
    assert.match(src, new RegExp(`v-model="${field}"\\s+type="password"\\s+autocomplete="off"`), f)
  }
  // The pairing code stays inside the panel: the screen passes it nothing and reads none.
  for (const f of VUE) assert.doesNotMatch(read(f), /\botp\b|revealOtp/i, f)
})

test('theme tokens only, new files under 32 KB', () => {
  for (const f of FILES) {
    assert.doesNotMatch(read(f), /#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(/i, f)
    assert.ok(statSync(new URL(f, SRC)).size < 32 * 1024, f)
  }
})

test('Settings tab: titled groups, no primary action, the danger zone last with a destructive border', () => {
  const tab = read('components/remote/RemoteSettingsTab.vue')
  const order = ['RemoteConnectionSettings', 'RemoteSecuritySettings', 'RemotePushSettings', 'RemoteKeepAwakeRow', 'RemoteDangerZone']
    .map((c) => tab.indexOf(`<${c} />`))
  assert.ok(order.every((i, n) => i > 0 && (n === 0 || i > order[n - 1])), String(order))
  assert.equal((tab.match(/<SectionLabel as="h2">/g) ?? []).length, 4)
  const danger = read('components/remote/RemoteDangerZone.vue')
  assert.match(danger, /border-destructive\/50/)
  assert.equal((danger.match(/<Button variant="destructive"/g) ?? []).length, 2)
  assert.match(danger, /store\.revokeAll\(\)/)
  assert.match(danger, /store\.clearAuthToken\(\)/)
})

test('renaming in Settings needs no relay: only the name helper, no relay save', () => {
  const src = read('components/remote/RemoteConnectionSettings.vue')
  const saveName = src.slice(src.indexOf('async function saveName'), src.indexOf('</script>'))
  assert.match(saveName, /saveComputerName\(store, name\.value/)
  assert.doesNotMatch(saveName, /setConfig|relay|url\./i)
})

test('renaming shows the stored name even when nothing changed', () => {
  const src = read('components/remote/RemoteConnectionSettings.vue')
  const saveName = src.slice(src.indexOf('async function saveName'), src.indexOf('</script>'))
  // Not only on 'saved': ` Mac-Mini` over a saved `mac-mini` is 'unchanged' and must still read back.
  assert.match(saveName, /\} else \{\s*(\/\/[^\n]*\n\s*)?name\.value = status\.value\?\.device_alias/)
})

test('relay errors go under their own field, in setup and in Settings', () => {
  const setup = read('components/remote/RemoteSetupRelay.vue')
  assert.match(setup, /decision\.field === 'token'\) tokenError\.value = decision\.line/)
  for (const f of ['components/remote/RemoteSetupRelay.vue', 'components/remote/RemoteConnectionSettings.vue']) {
    assert.match(read(f), /relayErrorField\(e\) === 'token'\) tokenError\.value = errorText\(e, t\)/, f)
  }
})

test('a hidden Overview is never mounted, so no pairing link is made behind another tab', () => {
  const src = read('views/RemoteView.vue')
  assert.match(src, /<RemoteOverview\s[^>]*v-if="overviewSeen"[^>]*v-show="tab === 'overview'"/)
  assert.match(src, /if \(x === 'overview'\) overviewSeen\.value = true/)
  assert.match(src, /:shown="tab === 'overview'"/)
})

test('a kept Overview opens the pairing panel only in sight, and closes it when pairing ends', () => {
  const src = read('components/remote/RemoteOverview.vue')
  // D → C behind another tab (Revoke all, an idle expiry) must not mount the panel out of sight.
  assert.match(src, /<section v-if="pairOpen"[^>]*>[\s\S]*<RemotePairingPanel/)
  const effect = src.slice(src.indexOf('watchEffect(() => {'), src.indexOf('</script>'))
  assert.match(effect, /if \(props\.screen !== 'pair' \|\| props\.paused\) pairOpen\.value = false/)
  assert.match(effect, /else if \(props\.shown\) pairOpen\.value = true/)
  assert.equal((src.match(/<RemotePairingPanel/g) ?? []).length, 1)
})

test('small parts: the allow sub-line is visible, a failed title lookup is retried, revoke uses the shared text', () => {
  const card = read('components/remote/RemoteComputerCard.vue')
  assert.match(card, /<p[^>]*>\{\{ t\('remote\.overview\.computer\.allowHint'\) \}\}<\/p>/)
  assert.doesNotMatch(card, /:hint="t\('remote\.overview\.computer\.allowHint'\)"/)
  assert.match(read('components/remote/RemotePhoneCard.vue'), /catch[\s\S]{0,200}lookedUp\.delete\(id\)/)
  assert.match(read('components/remote/RemoteDangerZone.vue'), /t\('remote\.revoke\.failed'/)
  for (const lang of ['en', 'vi']) {
    const remote = json(`i18n/locales/${lang}/remote.json`)
    assert.equal(remote.settingsTab.danger.revokeFailed, undefined, lang)
    assert.equal(remote.settings?.perRunHint, undefined, lang)
  }
})

test('a revoke that did not finish reads as a sentence, never the code or its steps', () => {
  const en = json('i18n/locales/en/errors.json').remote.revokeIncomplete
  const t = (key) => (key === 'errors.remote.revokeIncomplete' ? en : key)
  const raw = 'remote_revoke_incomplete: end_session: the stored session could not be deleted; clear_master_password: x'
  assert.equal(backendErrorText(raw, t), en)
  for (const lang of ['en', 'vi']) {
    const text = json(`i18n/locales/${lang}/errors.json`).remote.revokeIncomplete
    assert.ok(text?.trim(), lang)
    assert.doesNotMatch(text, /remote_|end_session|\{/, lang)
  }
})

test('the new texts use the agreed terms: pairing code, never OTP', () => {
  for (const lang of ['en', 'vi']) {
    const remote = json(`i18n/locales/${lang}/remote.json`)
    for (const group of ['page', 'intro', 'setup', 'overview', 'settingsTab']) {
      assert.doesNotMatch(JSON.stringify(remote[group]), /\bOTP\b/, `${lang} ${group}`)
    }
  }
  assert.match(json('i18n/locales/en/remote.json').settingsTab.security.passwordHint, /pairing code/)
  assert.match(json('i18n/locales/vi/remote.json').settingsTab.security.passwordHint, /mã ghép đôi/)
})
