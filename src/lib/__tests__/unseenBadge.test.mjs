// Unit tests for lib/unseenBadge.ts (unread count on the Dock / launcher / taskbar).
// Run: node --test src/lib/__tests__/unseenBadge.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { badgeMode, overlayBadgeText } from '../unseenBadge.ts'

test('badgeMode: macOS and Linux take a number, Windows an overlay icon', () => {
  assert.equal(badgeMode('macos'), 'count')
  assert.equal(badgeMode('linux'), 'count')
  assert.equal(badgeMode('windows'), 'overlay')
})

test('overlayBadgeText: nothing at 0, the digit up to 9, then 9+', () => {
  assert.equal(overlayBadgeText(0), null)
  assert.equal(overlayBadgeText(1), '1')
  assert.equal(overlayBadgeText(9), '9')
  assert.equal(overlayBadgeText(10), '9+')
  assert.equal(overlayBadgeText(250), '9+')
})

test('useUnseenBadge runs on every desktop OS and keeps the macOS Dock call', () => {
  const badge = readFileSync(new URL('../../composables/useUnseenBadge.ts', import.meta.url), 'utf8')
  assert.doesNotMatch(badge, /IS_MAC/, 'no longer macOS only')
  assert.match(badge, /badgeMode\(desktopOs\(navigator\.userAgent\)\)/)
  assert.match(badge, /setBadgeCount\(n \|\| undefined\)/)
  assert.match(badge, /setOverlayIcon\(/)
  assert.match(badge, /if \(isRemoteMode\(\)\) return/)
  const caps = JSON.parse(readFileSync(new URL('../../../src-tauri/capabilities/default.json', import.meta.url), 'utf8'))
  assert.ok(caps.permissions.includes('core:window:allow-set-badge-count'))
  assert.ok(caps.permissions.includes('core:window:allow-set-overlay-icon'))
  const bridge = JSON.parse(readFileSync(new URL('../../../src-tauri/capabilities/remote-bridge.json', import.meta.url), 'utf8'))
  assert.ok(!bridge.permissions.some((p) => p.includes('overlay')), 'the hidden bridge gets no window access')
})
