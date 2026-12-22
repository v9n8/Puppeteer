// Unit tests for lib/autoBackup.ts: the rules of the Automatic backup block.
// Run: node --test src/lib/__tests__/autoBackup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { QUICK_REFRESH_MS, SLOW_REFRESH_MS, canEnable, errorKey, keepInRange, passwordError, refreshDelay } from '../autoBackup.ts'

test('every backend code has its own message, an unknown one reads as other', () => {
  for (const code of ['folder_missing', 'no_permission', 'disk_full', 'file_in_use', 'no_folder', 'secret_store']) {
    assert.equal(errorKey(code), `autoBackup.errors.${code}`)
  }
  assert.equal(errorKey('other'), 'autoBackup.errors.other')
  assert.equal(errorKey('quota_exceeded'), 'autoBackup.errors.other')
  assert.equal(errorKey(''), 'autoBackup.errors.other')
})

test('keep is a whole number from 1 to 100', () => {
  for (const n of [1, 10, 100]) assert.equal(keepInRange(n), true, String(n))
  for (const n of [0, 101, -1, 2.5, Number.NaN]) assert.equal(keepInRange(n), false, String(n))
})

test('the password needs the minimum length, then a matching confirmation', () => {
  assert.equal(passwordError('', '', 8), 'tooShort')
  assert.equal(passwordError('1234567', '1234567', 8), 'tooShort')
  assert.equal(passwordError('12345678', '1234567x', 8), 'mismatch')
  // Spaces count: a trailing one is a different password, not a typo to forgive.
  assert.equal(passwordError('12345678', '12345678 ', 8), 'mismatch')
  assert.equal(passwordError('12345678', '12345678', 8), '')
  // Counts characters, as the backend does, not UTF-16 units.
  assert.equal(passwordError('😀😀😀😀😀😀😀😀', '😀😀😀😀😀😀😀😀', 8), '')
  assert.equal(passwordError('😀😀😀😀', '😀😀😀😀', 8), 'tooShort')
})

test('the status is read again soon while a run may be going, slowly otherwise', () => {
  assert.equal(refreshDelay(true, 0), QUICK_REFRESH_MS, 'a run is going')
  assert.equal(refreshDelay(false, 3), QUICK_REFRESH_MS, 'a save may have started one')
  assert.equal(refreshDelay(false, 0), SLOW_REFRESH_MS, 'only the hourly check can change it')
  assert.ok(SLOW_REFRESH_MS > QUICK_REFRESH_MS)
})

test('the switch needs a folder', () => {
  assert.equal(canEnable({ dir: null }), false)
  assert.equal(canEnable({ dir: '' }), false)
  assert.equal(canEnable({ dir: '/Users/me/Backups' }), true)
  assert.equal(canEnable({ dir: 'C:\\Users\\me\\OneDrive\\Backups' }), true)
})
