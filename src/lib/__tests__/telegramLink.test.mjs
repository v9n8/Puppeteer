// Unit tests for lib/telegramLink.ts: the same vectors as the Rust parser (bot_link.rs).
// Run: node --test src/lib/__tests__/telegramLink.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { parseTelegramLink } from '../telegramLink.ts'

const root = new URL('../../../', import.meta.url)
const VECTORS = JSON.parse(readFileSync(new URL('src-tauri/src/slack_threads/telegram/fixtures/link_vectors.json', root), 'utf8'))

test('telegram link vectors match', () => {
  assert.ok(VECTORS.length >= 30)
  for (const v of VECTORS) assert.deepEqual(parseTelegramLink(v.input), v.expect, v.input)
})

test('telegram link: ends trimmed like Rust str::trim (Unicode White_Space only)', () => {
  assert.deepEqual(parseTelegramLink('\u0085https://t.me/c/1/2\u0085')?.message, 2)
  assert.equal(parseTelegramLink('\ufeffhttps://t.me/c/1/2'), null)
  assert.ok(VECTORS.some((v) => v.input.startsWith('\ufeff')) && VECTORS.some((v) => v.input.startsWith('\u0085')), 'both sides read these vectors')
})

test('telegram link: ids past 2^53 - 1 are refused, not rounded', () => {
  assert.equal(parseTelegramLink('https://t.me/c/9007199254740991/1')?.chatId, 9007199254740991)
  assert.equal(parseTelegramLink('https://t.me/c/9007199254740992/1'), null)
  assert.equal(parseTelegramLink('https://t.me/c/9007199254740993/1'), null)
})
