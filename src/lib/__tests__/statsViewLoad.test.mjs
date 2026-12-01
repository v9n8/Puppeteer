// Stats page: days are the user's local days, a failed load shows the error
// (not "no data yet"), and only the newest of overlapping loads lands.
// Static check: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/statsViewLoad.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const VIEW = new URL('../../views/StatsView.vue', import.meta.url)
const src = readFileSync(VIEW, 'utf8')

test('the range uses local days and sends the UTC offset', () => {
  const range = src.match(/function rangeToDates\([^)]*\)[^{]*\{([\s\S]*?)\n\}/)
  assert.ok(range, 'rangeToDates not found')
  assert.doesNotMatch(range[1], /\.toISOString\(\)/)
  assert.match(range[1], /localYmd\(start\)[\s\S]*localYmd\(now\)/)
  assert.match(src, /tz_offset_min: -new Date\(\)\.getTimezoneOffset\(\)/)
})

test('the empty state is hidden while an error shows', () => {
  assert.match(src, /<!-- Empty state -->\s*<div\s+v-if="!loading && !hasData && !error"/)
})

test('only the newest load writes stats, error or loading', () => {
  const load = src.match(/async function load\(\) \{([\s\S]*?)\n\}/)
  assert.ok(load, 'load not found')
  const body = load[1]
  assert.match(body, /const isLatest = latestLoad\.begin\(/)
  assert.match(body, /if \(isLatest\(\)\) stats\.value = /)
  assert.match(body, /catch \(e\) \{\s*if \(!isLatest\(\)\) return[\s\S]*error\.value = /)
  assert.match(body, /finally \{\s*if \(isLatest\(\)\) loading\.value = false/)
})
