// Unit tests for lib/remotePairing.ts (phone pairing panel) plus source guards on
// the panel and its dialog wrapper.
// Run: node --test src/lib/__tests__/remotePairing.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, statSync } from 'node:fs'
import {
  authFailKey, formatCountdown, formatPairingCode, hasPairedPhone, idleLeft, needsRepairConfirm, pairingStep,
  secondsLeft,
} from '../remotePairing.ts'

const url = (rel) => new URL(`../../${rel}`, import.meta.url)
const read = (rel) => readFileSync(url(rel), 'utf8')
const json = (rel) => JSON.parse(read(rel))
const locale = (lang, ns) => json(`i18n/locales/${lang}/${ns}.json`)
const lookup = (obj, path) => path.split('.').reduce((o, k) => o?.[k], obj)
// Remote keys are `remote.<path>`; the namespace file holds `<path>`.
const remoteMsg = (lang, key) => lookup(locale(lang, 'remote'), key.replace(/^remote\./, ''))
const render = (msg, params) => msg.replace(/\{(\w+)\}/g, (_, k) => String(params[k]))
const names = (msg) => [...msg.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort()

const PANEL = 'components/remote/RemotePairingPanel.vue'
const MODAL = 'components/remote/RemoteSessionModal.vue'

test('the pairing code reads as two groups of three', () => {
  assert.equal(formatPairingCode('482917'), '482 917')
  assert.equal(formatPairingCode(' 482917 '), '482 917')
  assert.equal(formatPairingCode('12345'), '12345')
  assert.equal(formatPairingCode(''), '')
})

test('the countdown clamps at zero and shows m:ss', () => {
  assert.equal(secondsLeft(1_000_102, 1_000_000), 102)
  assert.equal(secondsLeft(1_000_000, 1_000_050), 0)
  assert.equal(formatCountdown(102), '1:42')
  assert.equal(formatCountdown(9), '0:09')
  assert.equal(formatCountdown(0), '0:00')
  assert.equal(formatCountdown(-5), '0:00')
})

test('an auth failure reason maps to a translated line', () => {
  assert.equal(authFailKey('bad_otp'), 'remote.session.reason.badOtp')
  assert.equal(authFailKey('locked'), 'remote.session.reason.locked')
  assert.equal(authFailKey('xyz'), 'remote.session.reason.unknown')
  assert.equal(authFailKey(''), 'remote.session.reason.unknown')
  for (const lang of ['en', 'vi']) {
    for (const r of ['bad_otp', 'locked', 'xyz']) {
      assert.equal(typeof remoteMsg(lang, authFailKey(r)), 'string', `${lang} ${authFailKey(r)}`)
    }
  }
  assert.equal(remoteMsg('vi', authFailKey('bad_otp')), 'Mã hoặc mật khẩu sai')
  assert.equal(remoteMsg('vi', authFailKey('locked')), 'Hết lượt hoặc mã đã hết hạn')
})

test('the idle expiry reads in days, hours or minutes in both languages', () => {
  const week = 7 * 24 * 3600
  assert.deepEqual(idleLeft(week - 1), { key: 'remote.session.idleLeft.days', params: { d: 6, h: 23 } })
  assert.deepEqual(idleLeft(3 * 3600 + 5 * 60), { key: 'remote.session.idleLeft.hours', params: { h: 3, m: 5 } })
  assert.deepEqual(idleLeft(59), { key: 'remote.session.idleLeft.minutes', params: { m: 0 } })
  assert.deepEqual(idleLeft(-10), { key: 'remote.session.idleLeft.minutes', params: { m: 0 } })
  for (const secs of [week - 1, 3 * 3600 + 5 * 60, 59]) {
    const { key, params } = idleLeft(secs)
    const en = remoteMsg('en', key)
    const vi = remoteMsg('vi', key)
    assert.equal(typeof en, 'string', `en ${key}`)
    assert.equal(typeof vi, 'string', `vi ${key}`)
    assert.deepEqual(names(en), Object.keys(params).sort(), `en ${key}`)
    assert.deepEqual(names(vi), Object.keys(params).sort(), `vi ${key}`)
  }
  assert.equal(render(remoteMsg('vi', 'remote.session.idleLeft.days'), { d: 6, h: 23 }), 'còn 6 ngày 23 giờ')
  assert.equal(render(remoteMsg('en', 'remote.session.idleLeft.days'), { d: 6, h: 23 }), '6 d 23 h left')
})

test('re-pairing asks first only while a phone is paired', () => {
  const none = { session_authenticated: false, session_idle_expires_at: null }
  assert.equal(hasPairedPhone(null), false)
  assert.equal(hasPairedPhone(none), false)
  assert.equal(hasPairedPhone({ ...none, session_authenticated: true }), true)
  assert.equal(hasPairedPhone({ ...none, session_idle_expires_at: 2_000 }), true)
  assert.equal(hasPairedPhone({ ...none, session_idle_expires_at: 2_000 }, 1_000), true)
  // A credential past its idle expiry needs a code anyway: nothing to sign out.
  assert.equal(hasPairedPhone({ ...none, session_idle_expires_at: 2_000 }, 2_000), false)
  assert.equal(hasPairedPhone({ session_authenticated: true, session_idle_expires_at: 2_000 }, 3_000), true)
})

test('pairing another phone asks while one is connected, even on a stale status', () => {
  const none = { session_authenticated: false, session_idle_expires_at: null }
  // The status from minting the link says nobody is paired until the refresh after sign-in lands.
  assert.equal(needsRepairConfirm('connected', none, 1_000), true)
  assert.equal(needsRepairConfirm('paired', none, 1_000), true)
  assert.equal(needsRepairConfirm('waiting-for-scan', none, 1_000), false)
  assert.equal(needsRepairConfirm('waiting-for-scan', null), false)
  assert.equal(needsRepairConfirm('auth-failed', { ...none, session_idle_expires_at: 2_000 }, 1_000), true)
  assert.match(read(PANEL), /if \(needsRepairConfirm\(phase\.value, store\.status, now\.value\)\) \{\n\s+const ok = await confirm\(/)
})

test('the step guide follows the phase', () => {
  assert.equal(pairingStep('creating'), 1)
  assert.equal(pairingStep('waiting-for-scan'), 1)
  assert.equal(pairingStep('controller-joined'), 2)
  assert.equal(pairingStep('auth-failed'), 2)
  assert.equal(pairingStep('connected'), 3)
  for (const p of ['paired', 'expired', 'error', 'disabled']) assert.equal(pairingStep(p), null, p)
})

test('the pairing code is never logged or toasted', () => {
  for (const file of [PANEL, MODAL]) {
    const lines = read(file).split('\n')
    const hits = lines.filter((l) => /console\.|toast\./.test(l) && /otp/i.test(l))
    assert.deepEqual(hits, [], file)
  }
  // The code stays in the panel: nothing hands it to the store.
  assert.doesNotMatch(read(PANEL), /store\.\w+\([^)]*otp/i)
  assert.match(read(PANEL), /onBeforeUnmount\(\(\) => \{\n\s+disposed = true\n\s+clearCode\(\)/)
  assert.match(read(PANEL), /watch\(codeUsable, \(ok\) => \{\n\s+if \(!ok\) clearCode\(\)/)
})

test('screen readers hear the code once, a copy takes only the digits, and phase changes are announced', () => {
  const panel = read(PANEL)
  // select-all only on the visible digits, never on a node holding the sr-only label.
  assert.doesNotMatch(panel, /<p[^>]*select-all/)
  assert.equal((panel.match(/<span class="select-all" aria-hidden="true">\{\{ formatPairingCode\(otp\) \}\}<\/span>/g) ?? []).length, 2)
  assert.equal((panel.match(/aria-hidden="true">\{\{ t\('remote\.session\.pairingCode'\) \}\}/g) ?? []).length, 2)
  assert.match(panel, /<p class="sr-only" aria-live="polite">\{\{ liveText \}\}<\/p>/)
  const live = panel.slice(panel.indexOf('const liveText'), panel.indexOf('const STEP_KEYS'))
  assert.doesNotMatch(live, /otp|codeSecs|formatCountdown/)
})

test('the panel works outside a dialog and the dialog only wraps it', () => {
  const panel = read(PANEL)
  assert.doesNotMatch(panel, /\bModal\b.*from '@\/components\/ui'|import Modal/)
  assert.doesNotMatch(panel, /watch\(\(\) => props\.runId/)
  assert.ok(statSync(url(PANEL)).size < 32 * 1024, 'panel stays under 32 KB')
  const modal = read(MODAL)
  assert.match(modal, /<RemotePairingPanel/)
  assert.doesNotMatch(modal, /listen\(|createSessionLink/)
})

test('pairing texts exist in en and vi, and the controller asks for the pairing code', () => {
  const keys = [
    'pairingCode', 'codeAria', 'codeExpiresIn', 'codeExpired', 'orMasterPassword', 'codeWillShow',
    'steps.label', 'steps.scan', 'steps.enter', 'steps.done',
    'reason.badOtp', 'reason.locked', 'reason.unknown',
    'idleLeft.days', 'idleLeft.hours', 'idleLeft.minutes',
    'pairedIdle', 'pairAnother', 'confirmPairAnother.title', 'confirmPairAnother.message',
    'confirmPairAnother.confirmLabel', 'idleExpiry', 'live.codeShown', 'live.paired',
  ]
  for (const lang of ['en', 'vi']) {
    const session = locale(lang, 'remote').session
    for (const k of keys) assert.equal(typeof lookup(session, k), 'string', `${lang} remote.session.${k}`)
    assert.ok(!('enterMasterOnPhone' in session), `${lang} old master-password-only hint removed`)
  }
  assert.match(locale('en', 'controller').otp.subtitle, /pairing code shown on your computer.*master password/)
  assert.match(locale('vi', 'controller').otp.subtitle, /mã ghép đôi hiện trên máy tính.*mật khẩu chính/)
  assert.doesNotMatch(locale('vi', 'controller').otp.subtitle, /master từ xa/)
  // The sidebar button and the Remote control screen's pairing title carry the same words.
  assert.equal(locale('en', 'misc').remoteIndicator.pair, 'Pair a phone')
  assert.equal(locale('vi', 'misc').remoteIndicator.pair, 'Ghép điện thoại')
  assert.equal(locale('en', 'remote').overview.pair.title, 'Pair a phone')
  assert.equal(locale('vi', 'remote').overview.pair.title, 'Ghép điện thoại')
})

// Body of a top-level `async function <name>(` up to its closing `}` line.
const fnBody = (src, name) => {
  const i = src.indexOf(`async function ${name}(`)
  assert.ok(i >= 0, name)
  return src.slice(i, src.indexOf('\n}\n', i))
}

test('a panel closed while it waits makes no link and changes nothing', () => {
  const panel = read(PANEL)
  const open = fnBody(panel, 'openFlow')
  // Every await on the way to a new link is followed by the unmount check.
  assert.match(open, /const s = await store\.refreshStatus\(\)\n\s+(\/\/[^\n]*\n\s+)*if \(disposed\) return\n/)
  assert.match(open, /\}\n\s+if \(disposed\) return\n\s+await createLink\(\)\s*$/)
  assert.match(fnBody(panel, 'createLink'), /= await store\.createSessionLink\([^)]*\)\n\s+(\/\/[^\n]*\n\s+)*if \(disposed\) return\n/)
  assert.match(fnBody(panel, 'enableAndCreate'), /await store\.enable\(\)\n\s+if \(disposed\) return\n/)
  assert.match(fnBody(panel, 'onPhoneLeft'), /const s = await store\.refreshStatus\(\)\n\s+if \(disposed\) return\n/)
  assert.match(fnBody(panel, 'pairAnother'), /if \(!ok \|\| disposed\) return/)
  assert.match(panel, /await subscribe\(\)\n\s+if \(disposed\) return\n\s+await openFlow\(\)/)
})

test('pairing errors are logged, never swallowed', () => {
  const panel = read(PANEL)
  assert.match(panel, /import \{ logIgnored \} from '@\/lib\/globalErrors'/)
  assert.match(fnBody(panel, 'openFlow'), /catch \(e\) \{\n(\s+\/\/[^\n]*\n)*\s+logIgnored\('remote\.pairingStatus', e\)/)
  // No empty or comment-only catch block, and no silent promise catch.
  assert.doesNotMatch(panel, /catch\s*(\([^)]*\))?\s*\{\s*((\/\/[^\n]*|\/\*[\s\S]*?\*\/)\s*)*\}/)
  assert.doesNotMatch(panel, /\.catch\(\(\)\s*=>\s*(\{\s*\}|undefined|null|void 0)\s*\)/)
})
