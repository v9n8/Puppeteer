// Unit tests for lib/viewerEncoding.ts (the encoding picker's list and its
// per-file memory for the session). The Rust side checks its list against this file.
// Run: node --test src/lib/__tests__/viewerEncoding.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ENCODINGS, rememberEncoding, rememberedEncoding } from '../viewerEncoding.ts'

test('the picker offers the 11 encodings of the backend, UTF-8 first', () => {
  assert.deepEqual([...ENCODINGS], ['UTF-8', 'UTF-16LE', 'UTF-16BE', 'Shift_JIS', 'EUC-JP', 'ISO-2022-JP', 'GBK', 'gb18030', 'Big5', 'EUC-KR', 'windows-1252'])
})

test('a choice is remembered per key; null goes back to auto', () => {
  assert.equal(rememberedEncoding('p\na.csv'), null)
  rememberEncoding('p\na.csv', 'Shift_JIS')
  rememberEncoding('p\nb.csv', 'UTF-8')
  assert.equal(rememberedEncoding('p\na.csv'), 'Shift_JIS')
  assert.equal(rememberedEncoding('p\nb.csv'), 'UTF-8')
  rememberEncoding('p\na.csv', null)
  assert.equal(rememberedEncoding('p\na.csv'), null)
})

test('the memory keeps the newest 200 keys', () => {
  for (let i = 0; i < 210; i++) rememberEncoding(`k${i}`, 'EUC-JP')
  assert.equal(rememberedEncoding('k0'), null)
  assert.equal(rememberedEncoding('k9'), null)
  assert.equal(rememberedEncoding('k10'), 'EUC-JP')
  assert.equal(rememberedEncoding('k209'), 'EUC-JP')
  // Choosing again makes a key the newest.
  rememberEncoding('k10', 'GBK')
  rememberEncoding('extra', 'GBK')
  assert.equal(rememberedEncoding('k10'), 'GBK')
  assert.equal(rememberedEncoding('k11'), null)
})
