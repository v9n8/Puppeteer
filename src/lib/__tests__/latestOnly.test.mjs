// Unit tests for lib/latestOnly.ts (the newest of overlapping async calls wins).
// Run: node --test src/lib/__tests__/latestOnly.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { latestOnly } from '../latestOnly.ts'

test('latestOnly: an older call is stale once a newer one begins', () => {
  const begin = latestOnly()
  const first = begin()
  assert.equal(first(), true)
  const second = begin()
  assert.equal(first(), false)
  assert.equal(second(), true)
})

test('latestOnly: out-of-order completion leaves only the later result', async () => {
  const begin = latestOnly()
  let shown = 'none'
  const run = async (label, ms) => {
    const current = begin()
    await new Promise((r) => setTimeout(r, ms))
    if (current()) shown = label
  }
  await Promise.all([run('older', 30), run('newer', 5)])
  assert.equal(shown, 'newer')
})

test('FileTree guards watchError writes with latestOnly', () => {
  const src = readFileSync(new URL('../../components/FileTree.vue', import.meta.url), 'utf8')
  assert.match(src, /from '@\/lib\/latestOnly'/)
  assert.match(src, /if \(current\(\)\) watchError\.value = true/)
})
