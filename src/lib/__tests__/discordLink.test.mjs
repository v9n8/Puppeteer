// Unit tests for lib/discordLink.ts: the same vectors as the Rust parser (discord/link.rs).
// Run: node --test src/lib/__tests__/discordLink.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { isDiscordLink, parseDiscordLink } from '../discordLink.ts'

const root = new URL('../../../', import.meta.url)
const VECTORS = JSON.parse(readFileSync(new URL('src-tauri/src/slack_threads/discord/fixtures/link_vectors.json', root), 'utf8'))

test('discord link vectors match', () => {
  assert.ok(VECTORS.length >= 30)
  for (const v of VECTORS) assert.deepEqual(parseDiscordLink(v.input), v.expect, JSON.stringify(v.input))
})

test('routing only claims Discord hosts', () => {
  assert.equal(isDiscordLink('https://discord.com/channels/1/2'), true, 'a bad path is still a Discord link (the parser explains)')
  assert.equal(isDiscordLink('https://ptb.discord.com/channels/@me/1'), true)
  for (const other of [
    'https://acme.slack.com/archives/C1/p1700000000000100',
    'https://t.me/c/1/2',
    'https://discord.com.evil.com/channels/1/2',
    'https://evil.com/discord.com/channels/1/2',
    'https://discord.com@evil.com/channels/1/2',
    'https://discord.gg/abc',
    '',
  ]) assert.equal(isDiscordLink(other), false, other)
})

test('ids past 2^53 stay exact strings; u64::MAX + 1 is refused', () => {
  assert.deepEqual(parseDiscordLink('https://discord.com/channels/18446744073709551615/9007199254740993'), {
    ok: true, guild: '18446744073709551615', channel: '9007199254740993', message: null,
  })
  assert.equal(parseDiscordLink('https://discord.com/channels/18446744073709551616/9007199254740993').ok, false)
})
