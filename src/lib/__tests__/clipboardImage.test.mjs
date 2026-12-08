// AU-33: on Linux an image paste reaches the page empty; the composer asks the native clipboard.
// Run: node --test src/lib/__tests__/clipboardImage.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { isLinuxAgent, wantsNativeImage } from '../clipboardImage.ts'

test('isLinuxAgent: WebKitGTK yes; macOS, Windows, Android no', () => {
  assert.equal(isLinuxAgent('Mozilla/5.0 (X11; Linux aarch64) AppleWebKit/605.1.15 (KHTML, like Gecko)'), true)
  assert.equal(isLinuxAgent('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15'), false)
  assert.equal(isLinuxAgent('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/158.0'), false)
  assert.equal(isLinuxAgent('Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36'), false)
})

test('wantsNativeImage: the empty pastes WebKitGTK gives for an image', () => {
  assert.equal(wantsNativeImage({ types: [], text: '', files: 0 }, true), true, 'Ctrl+V')
  assert.equal(wantsNativeImage({ types: ['text/plain'], text: '', files: 0 }, true), true, 'Ctrl+Shift+V')
})

test('wantsNativeImage: never off Linux', () => {
  assert.equal(wantsNativeImage({ types: [], text: '', files: 0 }, false), false)
})

test('wantsNativeImage: not when the paste carried text, a file or a copied-file list', () => {
  assert.equal(wantsNativeImage({ types: ['text/plain'], text: 'hi', files: 0 }, true), false)
  assert.equal(wantsNativeImage({ types: ['Files'], text: '', files: 1 }, true), false)
  assert.equal(wantsNativeImage({ types: ['text/uri-list'], text: '', files: 0 }, true), false)
})

test('clipboardImageError: known backend codes become a sentence key, anything else a read failure', async () => {
  const { clipboardImageError } = await import('../clipboardImage.ts')
  assert.equal(clipboardImageError('image_too_large'), 'tooLarge')
  assert.equal(clipboardImageError(new Error('image_too_large')), 'tooLarge')
  assert.equal(clipboardImageError('clipboard_timeout'), 'timeout')
  assert.equal(clipboardImageError('task 7 panicked'), 'readFailed')
})
