// Unit tests for controller/pairingSecret.ts (phone code entry).
// Run: node --test src/lib/__tests__/controllerPairingSecret.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pairingSecret } from '../../controller/pairingSecret.ts'

test('a pairing code typed in the desktop grouping is sent without its space', () => {
  assert.equal(pairingSecret('482 917'), '482917')
  assert.equal(pairingSecret(' 482  917 '), '482917')
  assert.equal(pairingSecret('482917'), '482917')
})

test('anything else is only trimmed, so a master password keeps its inner spaces', () => {
  assert.equal(pairingSecret('  correct horse battery  '), 'correct horse battery')
  assert.equal(pairingSecret('48 2917'), '48 2917')
  assert.equal(pairingSecret('482 9171'), '482 9171')
  assert.equal(pairingSecret(''), '')
})

test('the entry view sends the code through pairingSecret', () => {
  const src = readFileSync(new URL('../../controller/components/OtpEntryView.vue', import.meta.url), 'utf8')
  assert.match(src, /emit\('otp', pairingSecret\(code\.value\)\)/)
})
