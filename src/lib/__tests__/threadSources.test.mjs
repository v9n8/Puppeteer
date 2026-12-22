// Unit tests for lib/threadSources.ts (the Threads screen's source filter and badge).
// Run: node --test src/lib/__tests__/threadSources.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  threadSourceOf, enabledThreadSources, effectiveSourceFilter, filterThreadsBySource, showsSourceFilter, sourceIcon,
  addActions,
} from '../threadSources.ts'
import { channelType } from '../channelTypes.ts'

const root = new URL('../../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, root), 'utf8')

const prop = (id, effective) => ({
  id, stored: null, effective, locked: false, default: effective, degraded: [], reason_key: null,
})
const tree = ({ slack = false, discord = false, telegram = false } = {}) => [
  {
    module: 'integrations',
    enabled: true,
    locked: false,
    props: [prop('integrations.slack', slack), prop('integrations.discord', discord), prop('integrations.telegram', telegram)],
  },
]

test('a thread without a source is a Slack thread', () => {
  assert.equal(threadSourceOf({}), 'slack')
  assert.equal(threadSourceOf({ source: null }), 'slack')
  assert.equal(threadSourceOf({ source: 'telegram' }), 'telegram')
  assert.equal(threadSourceOf({ source: 'discord' }), 'discord')
  assert.equal(threadSourceOf({ source: 'bogus' }), 'slack')
})

test('enabled sources: registered and on only', () => {
  assert.deepEqual(enabledThreadSources(tree({ slack: true })), ['slack'])
  assert.deepEqual(enabledThreadSources(tree({ slack: true, telegram: true })), ['slack', 'telegram'])
  assert.deepEqual(enabledThreadSources(tree({ telegram: true })), ['telegram'])
  assert.deepEqual(enabledThreadSources(tree({ discord: true })), [], 'not registered yet')
  assert.deepEqual(enabledThreadSources(tree()), [])
})

test('a filter on a source that is off or unregistered falls back to all', () => {
  assert.equal(effectiveSourceFilter('slack', ['slack']), 'slack')
  assert.equal(effectiveSourceFilter('telegram', ['slack']), 'all')
  assert.equal(effectiveSourceFilter('slack', []), 'all')
  assert.equal(effectiveSourceFilter('all', ['slack']), 'all')
})

test('filtering keeps the threads of the source, all keeps every one', () => {
  const threads = [{ id: 'a' }, { id: 'b', source: 'slack' }, { id: 'c', source: 'telegram' }]
  assert.deepEqual(filterThreadsBySource(threads, 'all').map((t) => t.id), ['a', 'b', 'c'])
  assert.deepEqual(filterThreadsBySource(threads, 'slack').map((t) => t.id), ['a', 'b'])
  assert.deepEqual(filterThreadsBySource(threads, 'telegram').map((t) => t.id), ['c'])
})

test('the filter shows with two sources or more; the badge is the type icon', () => {
  assert.equal(showsSourceFilter(['slack']), false)
  assert.equal(showsSourceFilter(['slack', 'telegram']), true)
  assert.equal(sourceIcon('slack'), channelType('slack').icon)
  assert.equal(sourceIcon('telegram'), channelType('telegramImport').icon)
  assert.equal(sourceIcon('discord'), null)
})

test('the source filter has its own accessible name', () => {
  assert.match(read('src/components/slack/SlackSidebar.vue'), /v-model="sourceFilter"[^/]*:aria-label="t\('slackThread\.sourceFilter\.label'\)"/)
  for (const locale of ['en', 'vi']) {
    const msgs = JSON.parse(read(`src/i18n/locales/${locale}/slackThread.json`))
    assert.equal(typeof msgs.sourceFilter.label, 'string', locale)
  }
})

test('both Threads hosts render the reader only while a source is on', () => {
  for (const file of ['src/views/SlackView.vue', 'src/views/SlackThreadsWindow.vue']) {
    const text = read(file)
    assert.match(text, /<SlackThreadsPane\s+v-if="hasSource"/, file)
    assert.match(text, /<ThreadsNoSource v-else-if="features\.loaded"/, file)
    assert.ok(text.includes('enabledThreadSources(features.tree).length > 0'), file)
  }
})

test('add actions follow the enabled sources', () => {
  assert.deepEqual(addActions(enabledThreadSources(tree({ slack: true }))), ['slackLink'])
  assert.deepEqual(addActions(enabledThreadSources(tree({ telegram: true }))), ['telegramImport', 'telegramBot'])
  assert.deepEqual(addActions(enabledThreadSources(tree({ slack: true, telegram: true }))), ['slackLink', 'telegramImport', 'telegramBot'])
  assert.deepEqual(addActions([]), [])
  const sidebar = read('src/components/slack/SlackSidebar.vue')
  assert.ok(sidebar.includes("emit('add', action)"), 'each Add entry names its action')
  assert.ok(read('src/components/slack/SlackThreadsPane.vue').includes('addActions(sources.value)'))
})
