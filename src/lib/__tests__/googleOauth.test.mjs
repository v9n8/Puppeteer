// Unit tests for lib/googleOauth.ts: Google sign-in from another machine (AU-48).
// Run: node --test src/lib/__tests__/googleOauth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  canSubmitPaste, GOOGLE_OAUTH_CANCELLED, googleOauthErrorKey, googleRowLocked, isCurrentAttempt,
  isGoogleOauthCancelled,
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
