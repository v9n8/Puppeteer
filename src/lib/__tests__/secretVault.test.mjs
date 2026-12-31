// Unit tests for lib/secretVaultCore.ts (secret notes vault helpers).
// Run: node --test src/lib/__tests__/secretVault.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { MIN_VAULT_PASSWORD, contentBytes, lockOutcome, passwordProblem, vaultError } from '../secretVaultCore.ts'

test('vaultError reads bare codes and the throttle delay', () => {
  assert.deepEqual(vaultError('vault_locked'), { code: 'vault_locked', wait: null })
  assert.deepEqual(vaultError(new Error('wrong_password')), { code: 'wrong_password', wait: null })
  assert.deepEqual(vaultError('vault_throttled:12'), { code: 'vault_throttled', wait: 12 })
  assert.deepEqual(vaultError('keychain write failed: denied'), { code: null, wait: null })
})

test('passwordProblem', () => {
  assert.equal(passwordProblem('short', 'short'), 'short')
  assert.equal(passwordProblem('long enough', 'long enougH'), 'mismatch')
  assert.equal(passwordProblem('long enough', 'long enough'), null)
  assert.equal(passwordProblem('mật khẩu', 'mật khẩu'), null)
  assert.equal(passwordProblem('123456', '123456'), null)
  assert.equal(passwordProblem('12345', '12345'), 'short')
})

test('contentBytes counts UTF-8', () => {
  assert.equal(contentBytes('abc'), 3)
  assert.equal(contentBytes('ệ'), 3)
})

test('lockOutcome trusts the status read after a failed lock', () => {
  assert.equal(lockOutcome({ lockFailed: false, statusKnown: true, unlocked: false }), 'locked')
  assert.equal(lockOutcome({ lockFailed: true, statusKnown: true, unlocked: false }), 'locked')
  assert.equal(lockOutcome({ lockFailed: true, statusKnown: true, unlocked: true }), 'failed-open')
  assert.equal(lockOutcome({ lockFailed: true, statusKnown: false, unlocked: true }), 'failed-unknown')
})

test('vault password length: the same minimum as the backend', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/secret_vault.rs', import.meta.url), 'utf8')
  const found = [...rust.matchAll(/\bconst\s+MIN_PASSWORD_LEN\s*:\s*usize\s*=\s*(\d+)\s*;/g)]
  assert.equal(found.length, 1, 'MIN_PASSWORD_LEN must be declared once in secret_vault.rs')
  assert.equal(Number(found[0][1]), MIN_VAULT_PASSWORD)
})
