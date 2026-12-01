// Unit tests for scripts/check-file-growth.mjs (files over 48 000 B must not keep growing).
// Run: node --test src/lib/__tests__/checkFileGrowth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { verdict, inScope, storedSize } from '../../../scripts/check-file-growth.mjs'

const blocked = (before, after) => verdict({ before, after }).blocked

test('a file that stays under the cap passes, however much it grows', () => {
  assert.equal(blocked(10_000, 30_000), false)
  assert.equal(blocked(0, 48_000), false)
})

test('a file crossing the cap for the first time is blocked when it grows more than 256 B', () => {
  assert.equal(blocked(47_000, 49_000), true)
  assert.equal(blocked(0, 60_000), true)
  assert.equal(blocked(48_000, 48_257), true)
  assert.equal(blocked(47_900, 48_150), false)
})

test('a file already over the cap may grow by bridging lines (200 B)', () => {
  assert.equal(blocked(100_000, 100_200), false)
  assert.equal(blocked(100_000, 100_256), false)
})

test('a file already over the cap is blocked when it grows 300 B', () => {
  assert.equal(blocked(100_000, 100_300), true)
  assert.equal(blocked(100_000, 100_257), true)
})

test('a file over the cap that shrinks passes', () => {
  assert.equal(blocked(100_000, 90_000), false)
  assert.equal(blocked(100_000, 47_000), false)
})

test('size on disk counts CRLF as LF, so a Windows checkout measures like the stored blob', () => {
  const lf = 'fn line() {}\n'.repeat(7_300)
  const crlf = lf.replaceAll('\n', '\r\n')
  const before = Buffer.byteLength(lf)
  assert.equal(storedSize(Buffer.from(lf)), before)
  assert.equal(storedSize(Buffer.from(crlf)), before)
  // A 17 B bridging line on a CRLF checkout is +17 B, not +17 B plus one byte per line.
  const bridged = Buffer.from(crlf + 'mod bridge_x;   \r\n')
  assert.equal(storedSize(bridged) - before, 17)
  assert.equal(blocked(before, storedSize(bridged)), false)
  // A lone CR is content, not a line ending.
  assert.equal(storedSize(Buffer.from('a\rb\r\n')), 4)
})

test('scope: source trees and extensions only, no migrations or i18n json', () => {
  assert.equal(inScope('src/components/StreamLog.vue'), true)
  assert.equal(inScope('src-tauri/src/commands/runs.rs'), true)
  assert.equal(inScope('sidecar-mcp/lib/schedule-tools.mjs'), true)
  assert.equal(inScope('relay/src/main.rs'), true)
  assert.equal(inScope('scripts/check-file-growth.mjs'), true)
  assert.equal(inScope('src/i18n/locales/en/settings.json'), false)
  assert.equal(inScope('src-tauri/migrations/0001_init.sql'), false)
  assert.equal(inScope('src-tauri/build.rs'), false)
  assert.equal(inScope('docs/reports/plan.md'), false)
  assert.equal(inScope('landing/index.js'), false)
  assert.equal(inScope('pnpm-lock.yaml'), false)
  assert.equal(inScope('sidecar/node_modules/x/index.js'), false)
})
