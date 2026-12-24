// Unit tests for the plain-text transcript handed to the next engine on an engine
// switch (lib/entriesPlainText): repeated init banners and hooks-off notices are
// dropped (the screen folds them), and local command output keeps its columns.
// Run: node --test src/lib/__tests__/entriesPlainText.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { entriesToPlainText } from '../entriesPlainText.ts'

const system = (extra = {}) => ({ kind: 'system', model: 'claude-opus-5-5', ...extra })
const command = (extra = {}) => ({ kind: 'command', name: '', ...extra })
const log = (text, level = 'warn') => ({ kind: 'log', level, text })
const HOOKS_OFF = 'Your Claude Code hooks are off in this Puppeteer session. Your own hooks stay off here.'

test('AC-001: a repeated init banner is not copied; the first one is', () => {
  const out = entriesToPlainText([system(), system({ repeat: true })])
  assert.equal(out, '▸ session started (claude-opus-5-5)')
})

test('AC-002: nameless command output has no ⌘ line and keeps relative columns', () => {
  const out = entriesToPlainText([command({ stdout: 'a\n  b\n\n  c' })])
  assert.equal(out, '  → a\n      b\n\n      c')
})

test('AC-003: /compact keeps its head and first stdout line, never stdoutMore', () => {
  const out = entriesToPlainText([
    command({ name: '/compact', stdout: 'Compacted', stdoutMore: 'hidden detail' }),
  ])
  assert.equal(out, '⌘ /compact\n  → Compacted')
})

test('AC-004: a bang command keeps its head, with or without one line of stdout', () => {
  assert.equal(entriesToPlainText([command({ name: '!', args: 'ls' })]), '⌘ ! ls')
  assert.equal(entriesToPlainText([command({ name: '!', args: 'ls', stdout: 'x' })]), '⌘ ! ls\n  → x')
})

test('the /usage conversation reads as prompt, aligned output, next prompt', () => {
  const out = entriesToPlainText([
    system(),
    { kind: 'user', text: '/usage' },
    command({ stdout: 'Current session\n60%  Give g-dev\n25%  Other' }),
    system({ repeat: true }),
    { kind: 'user', text: 'hi' },
  ])
  assert.equal(
    out,
    '▸ session started (claude-opus-5-5)\n\n> /usage\n\n  → Current session\n    60%  Give g-dev\n    25%  Other\n\n> hi',
  )
})

test('a whitespace-only or CRLF-blank stdout line stays empty, no trailing spaces', () => {
  assert.equal(entriesToPlainText([command({ stdout: 'a\n   \nb' })]), '  → a\n\n    b')
  assert.equal(entriesToPlainText([command({ stdout: 'a\r\n\r\nb' })]), '  → a\r\n\n    b')
})

test('the hooks-off notice is kept once, at the first one, tagged repeats included', () => {
  const out = entriesToPlainText([
    { kind: 'user', text: 'hi' },
    log(HOOKS_OFF),
    { kind: 'text', text: 'a' },
    log(HOOKS_OFF),
    log(`[log:warn] ${HOOKS_OFF}`),
  ])
  assert.equal(out, `> hi\n\n[warn] ${HOOKS_OFF}\n\na`)
})

test('other repeated log lines and errors are all kept', () => {
  const out = entriesToPlainText([log('retrying'), log('retrying'), { kind: 'error', text: 'x' }])
  assert.equal(out, '[warn] retrying\n\n[warn] retrying\n\n[stderr] x')
})

test('a Codex log without the notice reads as before', () => {
  const out = entriesToPlainText([
    system({ model: 'gpt-5-codex' }),
    { kind: 'text', text: 'done' },
    log('info msg', 'info'),
  ])
  assert.equal(out, '▸ session started (gpt-5-codex)\n\ndone\n\n[info] info msg')
})
