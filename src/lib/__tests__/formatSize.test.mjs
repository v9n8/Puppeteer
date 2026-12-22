import test from 'node:test'
import assert from 'node:assert/strict'
import { formatSize } from '../formatSize.ts'

test('formatSize picks the largest unit under 1024', () => {
  assert.equal(formatSize(512), '512 B')
  assert.equal(formatSize(1023), '1023 B')
  assert.equal(formatSize(1536), '1.5 KB')
  assert.equal(formatSize(20 * 1024 * 1024), '20 MB')
  assert.equal(formatSize(2 * 1024 ** 3), '2.0 GB')
})
