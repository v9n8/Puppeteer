// Unit tests for lib/googleOauth.ts: Google sign-in from another machine (AU-48).
// Run: node --test src/lib/__tests__/googleOauth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  canSubmitPaste, GOOGLE_OAUTH_CANCELLED, GOOGLE_OAUTH_INVALID_CLIENT, googleOauthErrorKey, googleRowLocked,
  googleSignInErrorText, isCurrentAttempt, isGoogleOauthCancelled,
} from '../googleOauth.ts'

test('each backend sentinel maps to its message key', () => {
  assert.equal(googleOauthErrorKey('GOOGLE_PASTE_EMPTY'), 'accountLogin.googlePasteNotUrl')
  assert.equal(googleOauthErrorKey('GOOGLE_PASTE_NOT_URL'), 'accountLogin.googlePasteNotUrl')
  assert.equal(googleOauthErrorKey('GOOGLE_PASTE_WRONG_ADDRESS'), 'accountLogin.googlePasteWrongAddress')
  assert.equal(googleOauthErrorKey('GOOGLE_PASTE_STATE_MISMATCH'), 'accountLogin.googlePasteStateMismatch')
  assert.equal(googleOauthErrorKey('GOOGLE_PASTE_NO_CODE'), 'accountLogin.googlePasteNoCode')
  assert.equal(googleOauthErrorKey('GOOGLE_OAUTH_NO_ATTEMPT'), 'accountLogin.googleNoAttempt')
  assert.equal(googleOauthErrorKey(new Error('GOOGLE_PASTE_NO_CODE').message), 'accountLogin.googlePasteNoCode')
})

test('any other error has no key and is shown as is', () => {
  assert.equal(googleOauthErrorKey('Token exchange rejected: 400'), null)
  assert.equal(googleOauthErrorKey(''), null)
  assert.equal(googleOauthErrorKey(undefined), null)
})

test('a cancelled sign-in is recognised from a string or an Error', () => {
  assert.equal(isGoogleOauthCancelled(GOOGLE_OAUTH_CANCELLED), true)
  assert.equal(isGoogleOauthCancelled(new Error(GOOGLE_OAUTH_CANCELLED)), true)
  assert.equal(isGoogleOauthCancelled('Timed out waiting for Google authorization (10 min).'), false)
})

test('only a non-blank paste can be submitted', () => {
  assert.equal(canSubmitPaste(''), false)
  assert.equal(canSubmitPaste('   \n'), false)
  assert.equal(canSubmitPaste('  http://127.0.0.1:5000/?state=s&code=c  '), true)
})

test('only the current attempt may reset the shared sign-in state', () => {
  assert.equal(isCurrentAttempt('a2', 'a2'), true)
  assert.equal(isCurrentAttempt('a2', 'a1'), false)
  assert.equal(isCurrentAttempt(null, 'a1'), false)
})

test('a waiting re-auth locks Login and Validate on every row', () => {
  assert.equal(googleRowLocked(null, 'A', false), false)
  assert.equal(googleRowLocked('A', 'A', false), true)
  assert.equal(googleRowLocked('A', 'B', false), false)
  assert.equal(googleRowLocked('A', 'B', true), true)
  assert.equal(googleRowLocked(null, 'C', true), true)
})

test('a refused Client ID / Secret pair becomes its hint with Google\'s reason', () => {
  const t = (key, params) => `${key}|${params.reason}`
  const sentinel = `${GOOGLE_OAUTH_INVALID_CLIENT}: Google rejected the sign-in (invalid_client): Unauthorized`
  const hint = 'cloudAccounts.google.invalidClient|Google rejected the sign-in (invalid_client): Unauthorized'
  assert.equal(googleSignInErrorText(sentinel, t), hint)
  assert.equal(googleSignInErrorText(new Error(sentinel), t), hint)
  assert.equal(
    googleSignInErrorText('Google rejected the sign-in (invalid_grant): Bad Request', t),
    'Google rejected the sign-in (invalid_grant): Bad Request',
  )
  assert.equal(googleSignInErrorText(undefined, t), 'undefined')
  assert.equal(
    googleSignInErrorText(`${GOOGLE_OAUTH_INVALID_CLIENT}: Google rejected the sign-in (invalid_client): The OAuth client was not found.`, t),
    'cloudAccounts.google.invalidClient|Google rejected the sign-in (invalid_client): The OAuth client was not found',
  )
  // Validate (token refresh) reuses the same sentinel, so it gets the same hint.
  assert.equal(
    googleSignInErrorText(`${GOOGLE_OAUTH_INVALID_CLIENT}: Google rejected the token refresh (invalid_client): Unauthorized`, t),
    'cloudAccounts.google.invalidClient|Google rejected the token refresh (invalid_client): Unauthorized',
  )
})

const repoFile = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')

test('the sign-in error path is wired from the token exchange to both catch sites', () => {
  const googleRs = repoFile('src-tauri/src/commands/google.rs')
  assert.ok(googleRs.includes('token_exchange_error('))
  assert.ok(!googleRs.includes('Token exchange rejected'))
  assert.ok(googleRs.includes('token_refresh_error('))
  assert.ok(!googleRs.includes('Google rejected the token refresh: {body}'))
  const rustConst = repoFile('src-tauri/src/commands/google_token_error.rs')
    .match(/const GOOGLE_OAUTH_INVALID_CLIENT: &str = "([^"]+)";/)
  assert.equal(rustConst?.[1], GOOGLE_OAUTH_INVALID_CLIENT)
  const vue = repoFile('src/components/settings/GoogleAccountsSettings.vue')
  assert.ok((vue.match(/googleSignInErrorText\(/g) ?? []).length >= 2)
  for (const lang of ['en', 'vi']) {
    const hint = JSON.parse(repoFile(`src/i18n/locales/${lang}/cloudAccounts.json`)).google.invalidClient
    assert.ok(hint?.includes('{reason}'), lang)
  }
})
