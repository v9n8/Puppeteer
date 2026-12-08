// Unit tests for lib/googleOauth.ts: Google sign-in from another machine (AU-48).
// Run: node --test src/lib/__tests__/googleOauth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  canSubmitPaste, GOOGLE_OAUTH_CANCELLED, googleOauthErrorKey, isGoogleOauthCancelled,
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
