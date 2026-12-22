// Unit tests for lib/statsTab.ts (the Usage / Storage / Sessions tabs of the Stats screen).
// Run: node --test src/lib/__tests__/statsTab.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  sessionsOpenKey, statsOpenFromPayload, statsProjectFromQuery, statsSessionsPath, statsTabFromQuery, statsTabPath, statsTabQuery,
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
  const path = statsSessionsPath('p 1/ä', 'n1')
  assert.equal(path, '/stats?tab=sessions&project=p%201%2F%C3%A4&open=n1')
  const query = new URLSearchParams(path.split('?')[1])
  assert.equal(statsTabFromQuery(query.get('tab')), 'sessions')
  assert.equal(statsProjectFromQuery(query.get('project')), 'p 1/ä')
  assert.equal(statsProjectFromQuery(''), null)
  assert.equal(statsProjectFromQuery(undefined), null)
  assert.equal(statsProjectFromQuery(['p1']), null)
})

test('the same project asked again is a new request, so the tab sets its filter again', () => {
  // Main window: a link equal to the current URL would not navigate at all.
  const first = statsSessionsPath('p1')
  const again = statsSessionsPath('p1', 'other')
  assert.notEqual(first, again)
  const open = (path) => new URLSearchParams(path.split('?')[1]).get('open')
  assert.ok(open(first))
  assert.notEqual(sessionsOpenKey('p1', open(first)), sessionsOpenKey('p1', open(again)))
  // Stats window: the count of requests it was sent.
  assert.notEqual(sessionsOpenKey('p1', 1), sessionsOpenKey('p1', 2))
  assert.notEqual(sessionsOpenKey('p1', 1), sessionsOpenKey('p2', 1))
  assert.equal(sessionsOpenKey('p1', 1), sessionsOpenKey('p1', 1))
  assert.equal(sessionsOpenKey(null, 3), null, 'no project asked: the tab keeps its own')
})

test('an open Stats window reads the tab and project it is sent', () => {
  assert.deepEqual(statsOpenFromPayload({ tab: 'sessions', project: 'p1' }), { tab: 'sessions', project: 'p1' })
  assert.deepEqual(statsOpenFromPayload({ tab: 'storage', project: null }), { tab: 'storage', project: null })
  assert.deepEqual(statsOpenFromPayload({ tab: 'sessions' }), { tab: 'sessions', project: null })
  assert.equal(statsOpenFromPayload({ tab: 'nope' }), null)
  assert.equal(statsOpenFromPayload('storage'), null)
  assert.equal(statsOpenFromPayload(null), null)
})
