// Unit tests for lib/statsTab.ts (the Usage / Storage tabs of the Stats screen).
// Run: node --test src/lib/__tests__/statsTab.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { statsTabFromQuery, statsTabPath, statsTabQuery } from '../statsTab.ts'

test('statsTabFromQuery: only a known tab name counts', () => {
  assert.equal(statsTabFromQuery('storage'), 'storage')
  assert.equal(statsTabFromQuery('usage'), 'usage')
  assert.equal(statsTabFromQuery(undefined), null)
  assert.equal(statsTabFromQuery(null), null)
  assert.equal(statsTabFromQuery(''), null)
  assert.equal(statsTabFromQuery('Storage'), null)
  assert.equal(statsTabFromQuery(['storage']), null)
})

test('statsTabQuery / statsTabPath: Usage is the default and needs no query', () => {
  assert.deepEqual(statsTabQuery('usage'), {})
  assert.deepEqual(statsTabQuery('storage'), { tab: 'storage' })
  assert.equal(statsTabPath('/stats', 'usage'), '/stats')
  assert.equal(statsTabPath('/stats', 'storage'), '/stats?tab=storage')
  // What a link writes is what the screen reads back.
  assert.equal(statsTabFromQuery(new URLSearchParams(statsTabPath('/stats', 'storage').split('?')[1]).get('tab')), 'storage')
})

test('the tab labels exist in en and vi', () => {
  const read = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/stats.json`, import.meta.url), 'utf8'))
  assert.deepEqual(read('en').tabs, { usage: 'Usage', storage: 'Storage' })
  assert.deepEqual(read('vi').tabs, { usage: 'Sử dụng', storage: 'Dung lượng' })
})
