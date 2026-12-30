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
  assert.match(src, /<!-- Empty state -->\s*<EmptyState\s+v-if="!loading && !hasData && !error"/)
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

test('Backfill and Reset show on the Usage tab only; the window buttons on both', () => {
  const actions = src.match(/<template #actions>([\s\S]*?)\n {6}<\/template>\n {4}<\/PageHeader>/)
  assert.ok(actions, 'header actions not found')
  const usageOnly = actions[1].match(/<template v-if="tab === 'usage'">([\s\S]*?)\n {8}<\/template>/)
  assert.ok(usageOnly, 'usage-only actions not found')
  assert.match(usageOnly[1], /@click="doBackfill"/)
  assert.match(usageOnly[1], /@click="openReset"/)
  const rest = actions[1].replace(usageOnly[0], '')
  assert.doesNotMatch(rest, /doBackfill|openReset/)
  assert.match(rest, /<MergeBackButton v-if="windowed"/)
  assert.match(rest, /<DetachButton v-else/)
})

test('the Codex tag in the account cell is translated, not hardcoded', () => {
  assert.doesNotMatch(src, />Codex<\/span>/)
  assert.match(src, /t\('stats\.account\.codexTag'\)/)
  for (const lang of ['en', 'vi']) {
    const json = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/stats.json`, import.meta.url), 'utf8'))
    assert.equal(typeof json.account.codexTag, 'string')
  }
})
