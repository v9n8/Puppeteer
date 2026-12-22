// Unit tests for lib/statsTab.ts (the Usage / Storage / Sessions tabs of the Stats screen).
// Run: node --test src/lib/__tests__/statsTab.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  statsOpenFromPayload, statsProjectFromQuery, statsSessionsPath, statsTabFromQuery, statsTabPath, statsTabQuery,
} from '../statsTab.ts'

test('statsTabFromQuery: only a known tab name counts', () => {
  assert.equal(statsTabFromQuery('storage'), 'storage')
  assert.equal(statsTabFromQuery('usage'), 'usage')
  assert.equal(statsTabFromQuery('sessions'), 'sessions')
  assert.equal(statsTabFromQuery(undefined), null)
  assert.equal(statsTabFromQuery(null), null)
  assert.equal(statsTabFromQuery(''), null)
  assert.equal(statsTabFromQuery('Storage'), null)
  assert.equal(statsTabFromQuery(['storage']), null)
})

test('statsTabQuery / statsTabPath: Usage is the default and needs no query', () => {
  assert.deepEqual(statsTabQuery('usage'), {})
  assert.deepEqual(statsTabQuery('storage'), { tab: 'storage' })
  assert.deepEqual(statsTabQuery('sessions'), { tab: 'sessions' })
  assert.equal(statsTabPath('/stats', 'usage'), '/stats')
  assert.equal(statsTabPath('/stats', 'storage'), '/stats?tab=storage')
  assert.equal(statsTabPath('/stats', 'sessions'), '/stats?tab=sessions')
  // What a link writes is what the screen reads back.
  assert.equal(statsTabFromQuery(new URLSearchParams(statsTabPath('/stats', 'storage').split('?')[1]).get('tab')), 'storage')
})

test('the tab labels exist in en and vi', () => {
  const read = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/stats.json`, import.meta.url), 'utf8'))
  assert.deepEqual(read('en').tabs, { usage: 'Usage', storage: 'Storage', sessions: 'Sessions' })
  assert.deepEqual(read('vi').tabs, { usage: 'Sử dụng', storage: 'Dung lượng', sessions: 'Session' })
})

test('a project link opens the Sessions tab filtered to that project', () => {
  const path = statsSessionsPath('p 1/ä')
  assert.equal(path, '/stats?tab=sessions&project=p%201%2F%C3%A4')
  const query = new URLSearchParams(path.split('?')[1])
  assert.equal(statsTabFromQuery(query.get('tab')), 'sessions')
  assert.equal(statsProjectFromQuery(query.get('project')), 'p 1/ä')
  assert.equal(statsProjectFromQuery(''), null)
  assert.equal(statsProjectFromQuery(undefined), null)
  assert.equal(statsProjectFromQuery(['p1']), null)
})

test('an open Stats window reads the tab and project it is sent', () => {
  assert.deepEqual(statsOpenFromPayload({ tab: 'sessions', project: 'p1' }), { tab: 'sessions', project: 'p1' })
  assert.deepEqual(statsOpenFromPayload({ tab: 'storage', project: null }), { tab: 'storage', project: null })
  assert.deepEqual(statsOpenFromPayload({ tab: 'sessions' }), { tab: 'sessions', project: null })
  assert.equal(statsOpenFromPayload({ tab: 'nope' }), null)
  assert.equal(statsOpenFromPayload('storage'), null)
  assert.equal(statsOpenFromPayload(null), null)
})
