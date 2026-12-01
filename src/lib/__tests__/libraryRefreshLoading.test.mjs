// Library: a scan that returns early (project scope with no project) overtakes a
// scan still running, whose `finally` then skips `loading = false`. The early
// return must clear `loading` itself, or Refresh (disabled while loading) stays
// locked. Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/libraryRefreshLoading.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const VIEW = new URL('../../views/LibraryView.vue', import.meta.url)

test('Library scan clears loading on its early return', () => {
  const src = readFileSync(VIEW, 'utf8')
  const early = src.match(/async function scan\(\) \{[\s\S]*?if \(scope\.value === 'project' && !pid\) \{([\s\S]*?)\n  \}/)
  assert.ok(early, 'early-return branch of scan() not found')
  assert.match(early[1], /loading\.value = false[\s\S]*return$/)
  // Refresh is still tied to `loading`, which is why this matters.
  assert.match(src, /:disabled="loading"/)
})
