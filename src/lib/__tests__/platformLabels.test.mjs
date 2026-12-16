// Unit tests for lib/platformLabels.ts (per-OS "Reveal in …" key and shortcut modifier).
// Run: node --test src/lib/__tests__/platformLabels.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { revealTreeKey, modKey, quitMenuKey } from '../platformLabels.ts'
import { desktopOs } from '../terminalApps.ts'

test('revealTreeKey: one tree key per OS', () => {
  assert.equal(revealTreeKey('macos'), 'files.tree.revealInFinder')
  assert.equal(revealTreeKey('windows'), 'files.tree.revealInExplorer')
  assert.equal(revealTreeKey('linux'), 'files.tree.revealInFolder')
})

test('modKey: Cmd on macOS, Ctrl+ elsewhere, Ctrl+ for an unknown user agent', () => {
  assert.equal(modKey('macos'), '⌘')
  assert.equal(modKey('windows'), 'Ctrl+')
  assert.equal(modKey('linux'), 'Ctrl+')
  assert.equal(modKey(desktopOs('')), 'Ctrl+')
})

test('modKey fills a {mod} hint the way vue-i18n would', () => {
  const fill = (msg, os) => msg.replace('{mod}', modKey(os))
  assert.equal(fill('Save ({mod}S)', 'macos'), 'Save (⌘S)')
  assert.equal(fill('Save ({mod}S)', 'windows'), 'Save (Ctrl+S)')
  assert.equal(fill('{mod}↵ to send', 'linux'), 'Ctrl+↵ to send')
})

test('modKey() defaults to the OS of navigator.userAgent', () => {
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'navigator')
  const withUa = (userAgent) => Object.defineProperty(globalThis, 'navigator', { value: { userAgent }, configurable: true })
  try {
    withUa('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    assert.equal(modKey(), '⌘')
    withUa('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')
    assert.equal(modKey(), 'Ctrl+')
  } finally {
    if (saved) Object.defineProperty(globalThis, 'navigator', saved)
    else delete globalThis.navigator
  }
})

test('quitMenuKey: Exit on Windows, Quit on macOS and Linux', () => {
  assert.equal(quitMenuKey('windows'), 'menu.exit')
  assert.equal(quitMenuKey('macos'), 'menu.quit')
  assert.equal(quitMenuKey('linux'), 'menu.quit')
})
