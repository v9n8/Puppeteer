// Unit tests for lib/signInCheck.ts (the sign-in check before the first run:
// one call per engine and login source until the app closes) and the source
// of the composer notice that shows it.
// Run: node --test src/lib/__tests__/signInCheck.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createSignInChecks, signInKey, signInChecks } from '../signInCheck.ts'

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')
const messages = (lang) => JSON.parse(read(`src/i18n/locales/${lang}/streamLog.json`))

/** A `run` that counts its calls and answers `answer` (a function: per call). */
function counting(answer) {
  const calls = []
  const run = (engine, accountId) => {
    calls.push([engine, accountId])
    return typeof answer === 'function' ? answer(engine, accountId) : Promise.resolve(answer)
  }
  return { calls, run }
}

test('the module is pure: no Vue, DOM or @/ import', () => {
  const src = read('src/lib/signInCheck.ts')
  assert.doesNotMatch(src, /from ['"](vue|@\/)/)
  assert.doesNotMatch(src, /\b(document|window)\./)
  assert.equal(typeof signInChecks.ensure, 'function')
})

test('a key per engine and login source; the same id on another engine is another key', () => {
  assert.equal(signInKey('claude', null), signInKey('claude', null))
  assert.notEqual(signInKey('claude', 'a1'), signInKey('codex', 'a1'))
  assert.notEqual(signInKey('claude', 'a1'), signInKey('claude', null))
  assert.notEqual(signInKey('claude', 'a1'), signInKey('claude', 'a2'))
  // No id that joins into another engine's key.
  assert.notEqual(signInKey('claude', 'x'), signInKey('claudex', null))
})

test('a second send for the same engine and source runs no second check', async () => {
  const checks = createSignInChecks()
  const { calls, run } = counting(false)
  assert.equal(await checks.ensure('claude', null, run), false)
  assert.equal(await checks.ensure('claude', null, run), false)
  assert.deepEqual(calls, [['claude', null]])
})

test('checks asked at the same time share one call', async () => {
  const checks = createSignInChecks()
  let release
  const { calls, run } = counting(() => new Promise((resolve) => { release = resolve }))
  const first = checks.ensure('codex', 'a1', run)
  const second = checks.ensure('codex', 'a1', run)
  release(true)
  assert.deepEqual(await Promise.all([first, second]), [true, true])
  assert.equal(calls.length, 1)
})

test('another account or engine is checked once more, for its own source', async () => {
  const checks = createSignInChecks()
  const { calls, run } = counting(true)
  await checks.ensure('claude', 'a1', run)
  await checks.ensure('claude', 'a2', run)
  await checks.ensure('codex', 'a1', run)
  await checks.ensure('claude', 'a1', run)
  assert.deepEqual(calls, [['claude', 'a1'], ['claude', 'a2'], ['codex', 'a1']])
})

test('a check that fails is "could not check" and is not retried', async () => {
  const checks = createSignInChecks()
  const { calls, run } = counting(() => Promise.reject(new Error('unknown engine')))
  assert.equal(await checks.ensure('claude', null, run), null)
  assert.equal(await checks.ensure('claude', null, run), null)
  assert.equal(calls.length, 1)
  // A `run` that throws before it returns a promise is the same.
  const throwing = createSignInChecks()
  assert.equal(await throwing.ensure('codex', null, () => { throw new Error('boom') }), null)
})

test('the backend\'s "could not check" (null) stays null', async () => {
  const checks = createSignInChecks()
  assert.equal(await checks.ensure('claude', null, () => Promise.resolve(null)), null)
})

test('a signed-in account (its row changed) is checked once more; nothing else is', async () => {
  const checks = createSignInChecks()
  const { calls, run } = counting(false)
  const row = (id, status, at = null) => ({ id, status, last_checked_at: at })
  checks.noteAccounts('claude', [row('a1', 'unknown'), row('a2', 'ready', 't1')])
  await checks.ensure('claude', 'a1', run)
  await checks.ensure('claude', 'a2', run)
  await checks.ensure('claude', null, run)
  // The same rows again (a reload, another composer): no new check.
  checks.noteAccounts('claude', [row('a1', 'unknown'), row('a2', 'ready', 't1')])
  await checks.ensure('claude', 'a1', run)
  assert.equal(calls.length, 3)
  // Signed in through Open Accounts: status and check time change for a1 only.
  checks.dismiss(signInKey('claude', 'a1'))
  checks.noteAccounts('claude', [row('a1', 'ready', 't2'), row('a2', 'ready', 't1')])
  await checks.ensure('claude', 'a1', run)
  await checks.ensure('claude', 'a1', run)
  await checks.ensure('claude', 'a2', run)
  await checks.ensure('claude', null, run)
  assert.deepEqual(calls, [['claude', 'a1'], ['claude', 'a2'], ['claude', null], ['claude', 'a1']])
  assert.equal(checks.dismissed(signInKey('claude', 'a1')), true, 'a closed notice stays closed')
  // A Codex row with the same id is another source.
  checks.noteAccounts('codex', [row('a2', 'needs_login', 't9')])
  await checks.ensure('claude', 'a2', run)
  assert.equal(calls.length, 4)
})

test('dismissing is per engine and source', () => {
  const checks = createSignInChecks()
  const key = signInKey('claude', 'a1')
  assert.equal(checks.dismissed(key), false)
  checks.dismiss(key)
  assert.equal(checks.dismissed(key), true)
  assert.equal(checks.dismissed(signInKey('codex', 'a1')), false)
  assert.equal(checks.dismissed(signInKey('claude', null)), false)
})

test('the composer notice: checked off the send path, never blocks Send', () => {
  const notice = read('src/components/sessions/RunSignInNotice.vue')
  const check = read('src/components/sessions/useRunSignInCheck.ts')
  assert.match(check, /invoke<boolean \| null>\('check_engine_sign_in', \{ engine, accountId \}\)/)
  assert.match(check, /signInChecks\.ensure\(/)
  // A sign-in in Settings (any window) changes the account rows: noted for both engines.
  assert.match(check, /watch\(\[key, \(\) => \[claudeStore\.accounts, codexStore\.accounts\]\]/)
  assert.match(check, /signInChecks\.noteAccounts\('claude', claudeStore\.accounts\)/)
  assert.match(check, /signInChecks\.noteAccounts\('codex', codexStore\.accounts\)/)
  assert.match(check, /\{ immediate: true, deep: true \}/)
  assert.match(check, /!== pending\) return/)
  // Nothing is asked before the composer knows its engine and account.
  assert.match(check, /const sel = selection\.value\n\s+if \(!sel\) return/)
  // A late answer for an old engine or account fills only its own key; the
  // notice reads the current key.
  assert.match(check, /const k = signInKey\(sel\.engine, sel\.accountId\)/)
  assert.match(check, /signedOut\.value\[k\] = answer === false && !signInChecks\.dismissed\(k\)/)
  assert.match(check, /key\.value && signedOut\.value\[key\.value\]/)
  assert.doesNotMatch(notice, /invoke/)
  assert.match(notice, /<OpenAccountsButton \/>/)
  assert.match(notice, /streamLog\.signInCheck\.codex/)
  assert.match(notice, /streamLog\.signInCheck\.claude/)
  assert.match(notice, /:aria-label="t\('common\.close'\)"/)
  assert.doesNotMatch(notice, /disabled/)
  assert.match(read('src/components/sessions/RunComposer.vue'), /<RunSignInNotice \/>/)
  for (const sendPath of ['src/stores/runs.ts', 'src/components/sessions/useRunComposer.ts', 'src/components/sessions/useComposerEditResend.ts']) {
    assert.doesNotMatch(read(sendPath), /check_engine_sign_in|signInCheck/, sendPath)
  }
})

test('the notice text exists in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const { signInCheck } = messages(lang)
    assert.equal(typeof signInCheck?.claude, 'string', lang)
    assert.equal(typeof signInCheck?.codex, 'string', lang)
    assert.equal(typeof messages(lang).failure?.openAccounts, 'string', lang)
  }
})
