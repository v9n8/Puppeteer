// Unit tests for lib/serverTabs.ts (the Overview / Config / Projects / Activity / Security tabs of a server's detail).
// Run: node --test src/lib/__tests__/serverTabs.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { DEFAULT_SERVER_TAB, SERVER_TABS, serverTabFromQuery, serverTabQuery, visibleServerTabs } from '../serverTabs.ts'

const ids = (tabs) => tabs.map((tab) => tab.id)

test('a draft shows only Config; a saved server shows every tab in order', () => {
  assert.deepEqual(ids(visibleServerTabs(true)), ['config'])
  assert.deepEqual(ids(visibleServerTabs(false)), ['overview', 'config', 'projects', 'activity', 'security'])
  assert.equal(DEFAULT_SERVER_TAB, 'overview')
})

test('serverTabFromQuery: a visible tab name opens that tab', () => {
  assert.equal(serverTabFromQuery('projects', false), 'projects')
  assert.equal(serverTabFromQuery('activity', false), 'activity')
  assert.equal(serverTabFromQuery('security', false), 'security')
  assert.equal(serverTabFromQuery('config', false), 'config')
  assert.equal(serverTabFromQuery('overview', false), 'overview')
  assert.equal(serverTabFromQuery('config', true), 'config')
})

test('serverTabFromQuery: an unknown, missing or non-string value opens Overview', () => {
  for (const value of ['nope', 'Projects', '', undefined, null, ['projects'], 42, { tab: 'projects' }]) {
    assert.equal(serverTabFromQuery(value, false), 'overview', JSON.stringify(value))
  }
  // A tab whose task has not shipped yet is not in the table: Overview.
  assert.equal(serverTabFromQuery('logs', false), 'overview')
})

test('serverTabFromQuery: a draft ignores tabs it does not show and opens Config', () => {
  assert.equal(serverTabFromQuery('overview', true), 'config')
  assert.equal(serverTabFromQuery('projects', true), 'config')
  assert.equal(serverTabFromQuery('activity', true), 'config')
  assert.equal(serverTabFromQuery('security', true), 'config')
  assert.equal(serverTabFromQuery(undefined, true), 'config')
  assert.equal(serverTabFromQuery('nope', true), 'config')
})

test('serverTabFromQuery: a tab missing from the table falls back', () => {
  const tabs = [
    { id: 'overview', labelKey: 'x', showForDraft: false },
    { id: 'config', labelKey: 'y', showForDraft: false },
  ]
  assert.equal(serverTabFromQuery('projects', false, tabs), 'overview')
  assert.equal(serverTabFromQuery('config', false, tabs), 'config')
  // No tab for a draft at all: still a valid id.
  assert.equal(serverTabFromQuery('config', true, tabs), 'overview')
  // Overview absent: the first visible tab.
  assert.equal(serverTabFromQuery('nope', false, [{ id: 'projects', labelKey: 'z', showForDraft: false }]), 'projects')
})

test('serverTabQuery: Overview is the default and needs no query', () => {
  assert.deepEqual(serverTabQuery('overview'), {})
  assert.deepEqual(serverTabQuery('config'), { tab: 'config' })
  assert.deepEqual(serverTabQuery('projects'), { tab: 'projects' })
  assert.deepEqual(serverTabQuery('activity'), { tab: 'activity' })
  assert.deepEqual(serverTabQuery('security'), { tab: 'security' })
  // What the URL keeps is what the screen reads back.
  for (const tab of ['overview', 'config', 'projects', 'activity', 'security']) {
    assert.equal(serverTabFromQuery(serverTabQuery(tab).tab, false), tab)
  }
})

test('every tab label exists in en and vi', () => {
  const read = (lang) => JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/servers.json`, import.meta.url), 'utf8'))
  for (const lang of ['en', 'vi']) {
    const messages = read(lang)
    for (const tab of SERVER_TABS) {
      const value = tab.labelKey.split('.').slice(1).reduce((node, part) => node?.[part], messages)
      assert.equal(typeof value, 'string', `${lang}: ${tab.labelKey}`)
      assert.ok(value.length > 0, `${lang}: ${tab.labelKey}`)
    }
  }
})
