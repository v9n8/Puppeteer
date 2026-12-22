// Unit tests for lib/threadSources.ts (the Threads screen's source filter and badge).
// Run: node --test src/lib/__tests__/threadSources.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  threadSourceOf, enabledThreadSources, effectiveSourceFilter, filterThreadsBySource, showsSourceFilter, sourceIcon,
  addActions, openLinkLabelKey, sourceName, notFetchedText, addedToastText, warningKey, addLinkTexts, emptyHintKey,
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
  assert.deepEqual(enabledThreadSources(tree({ discord: true })), ['discord'])
  assert.deepEqual(enabledThreadSources(tree({ slack: true, discord: true, telegram: true })), ['slack', 'discord', 'telegram'])
  assert.ok(!enabledThreadSources(tree({ slack: true, telegram: true })).includes('discord'), 'Discord off: no discord source')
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
  assert.equal(sourceIcon('discord'), channelType('discord').icon)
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
  // The link action adds Discord links too: present with only Discord on.
  assert.deepEqual(addActions(enabledThreadSources(tree({ discord: true }))), ['slackLink'])
  assert.deepEqual(addActions(enabledThreadSources(tree({ slack: true, discord: true }))), ['slackLink'])
  const sidebar = read('src/components/slack/SlackSidebar.vue')
  assert.ok(sidebar.includes("emit('add', action)"), 'each Add entry names its action')
  assert.ok(read('src/components/slack/SlackThreadsPane.vue').includes('addActions(sources.value)'))
})

test('the header opens a thread where it lives: never "Open in Slack" on a Discord thread', () => {
  assert.equal(openLinkLabelKey('slack'), 'slackThread.header.openInSlack')
  assert.equal(openLinkLabelKey('discord'), 'slackThread.header.openInDiscord')
  assert.equal(openLinkLabelKey('telegram'), 'slackThread.header.openInTelegram')
  const header = read('src/components/slack/SlackThreadHeader.vue')
  assert.ok(header.includes('openLinkLabelKey(threadSourceOf(props.thread))'), 'the label follows the thread source')
  assert.ok(!header.includes("t('slackThread.header.openInSlack')"), 'no fixed Slack label left')
  for (const locale of ['en', 'vi']) {
    const msgs = JSON.parse(read(`src/i18n/locales/${locale}/slackThread.json`))
    for (const s of ['slack', 'discord', 'telegram']) {
      const key = openLinkLabelKey(s).split('.').slice(1)
      assert.equal(typeof key.reduce((o, k) => o?.[k], msgs), 'string', `${locale}: ${s}`)
    }
  }
})

test('the Add dialog routes Discord links to add_discord_thread and shows the Discord hint', () => {
  const dialog = read('src/components/slack/SlackAddDialog.vue')
  assert.ok(dialog.includes('discordOn.value && isDiscordLink(url.value)'), 'Discord links only while Discord is on')
  assert.ok(dialog.includes('parseDiscordLink(url.value)'), 'the FE parser flags a bad Discord link before submit')
  assert.ok(dialog.includes('store.addDiscord(link, projectId.value)'))
  assert.ok(dialog.includes('addLinkTexts(sources.value)'), 'the Discord hint comes with the link texts')
  assert.ok(read('src/stores/slackThreads.ts').includes("invoke<AddSlackThreadResult>('add_discord_thread'"))
})

// The en / vi message of a key with its `{params}` filled in (what the user reads).
const render = (locale, { key, params }) => {
  const msg = key.split('.').slice(1).reduce((o, k) => o?.[k], JSON.parse(read(`src/i18n/locales/${locale}/slackThread.json`)))
  assert.equal(typeof msg, 'string', `${locale}: ${key}`)
  return msg.replace(/\{(\w+)\}/g, (_, p) => params[p] ?? `{${p}}`)
}

test('"not fetched yet" names the thread\'s own source, never Slack on Discord or Telegram', () => {
  assert.equal(render('en', notFetchedText({ source: 'discord' })), 'Not fetched from Discord yet')
  assert.equal(render('en', notFetchedText({ source: 'telegram' })), 'Not fetched from Telegram yet')
  assert.equal(render('en', notFetchedText({})), 'Not fetched from Slack yet', 'a payload without a source is Slack')
  assert.equal(render('vi', notFetchedText({ source: 'discord' })), 'Chưa lấy từ Discord')
  assert.equal(render('vi', notFetchedText({ source: 'telegram' })), 'Chưa lấy từ Telegram')
  assert.ok(read('src/components/slack/SlackThreadHeader.vue').includes('t(notFetchedText(props.thread).key, notFetchedText(props.thread).params)'))
})

test('the Add toast says where the new thread is fetched from', () => {
  for (const [source, en, vi] of [
    ['discord', 'Thread added, fetching from Discord…', 'Đã thêm thread, đang lấy từ Discord…'],
    ['telegram', 'Thread added, fetching from Telegram…', 'Đã thêm thread, đang lấy từ Telegram…'],
    ['slack', 'Thread added, fetching from Slack…', 'Đã thêm thread, đang lấy từ Slack…'],
  ]) {
    assert.equal(render('en', addedToastText('created', source)), en)
    assert.equal(render('vi', addedToastText('created', source)), vi)
  }
  assert.equal(addedToastText('existing', 'discord').key, 'slackThread.add.existing')
  const pane = read('src/components/slack/SlackThreadsPane.vue')
  assert.ok(pane.includes("async function onAdded(res: AddSlackThreadResult, source: ThreadSource = 'telegram')"), 'the bot dialog adds Telegram threads')
  assert.ok(read('src/components/slack/SlackAddDialog.vue').includes("emit('added', res, source)"), 'the link dialog names Slack or Discord')
})

test('thread texts that named Slack are neutral or follow the source', () => {
  assert.deepEqual(['slack', 'discord', 'telegram'].map((s) => sourceName({ source: s })), ['Slack', 'Discord', 'Telegram'])
  assert.equal(render('en', { key: 'slackThread.phase.auth', params: { source: sourceName({ source: 'discord' }) } }), 'Checking the Discord token')
  assert.ok(read('src/components/slack/useSlackText.ts').includes('{ source: sourceName(thread) }'), 'the phase line passes the source')
  // Files: the "open it in Slack" hint only on Slack threads.
  assert.equal(warningKey('files_partial', { source: 'slack' }), 'files_partial')
  assert.equal(warningKey('files_partial', { source: 'discord' }), 'files_partial_other')
  assert.equal(warningKey('files_scope', { source: 'telegram' }), 'files_scope_other')
  assert.equal(warningKey('truncated', { source: 'discord' }), 'truncated')
  for (const locale of ['en', 'vi']) {
    const msgs = JSON.parse(read(`src/i18n/locales/${locale}/slackThread.json`))
    for (const text of [msgs.untitled, msgs.sidebar.empty, msgs.confirm.deleteTitle, msgs.warnings.files_partial_other, msgs.warnings.files_scope_other]) {
      assert.ok(!/Slack/.test(text), `${locale}: ${text}`)
    }
  }
  assert.ok(read('src/components/slack/SlackThreadBanner.vue').includes('warningText(w, thread)'))
  assert.ok(read('src/components/slack/SlackStatusIcon.vue').includes('warningText(w, thread)'))
})

test('the Add dialog speaks for the sources that are on: Discord only reads Discord, both read both', () => {
  const texts = (src, locale) => {
    const x = addLinkTexts(src)
    return { placeholder: render(locale, { key: x.placeholderKey, params: {} }), tip: x.tipKeys.map((key) => render(locale, { key, params: {} })).join('\n') }
  }
  assert.deepEqual(addLinkTexts(['slack']), { placeholderKey: 'slackThread.add.urlPlaceholder', tipKeys: ['slackThread.add.urlHint'] }, 'Slack only: unchanged')
  for (const locale of ['en', 'vi']) {
    const discord = texts(['discord'], locale)
    assert.match(discord.placeholder, /discord\.com\/channels/)
    assert.ok(!/slack/i.test(discord.placeholder + discord.tip), `${locale}: ${discord.placeholder} / ${discord.tip}`)
    assert.match(discord.tip, /Discord/)
    const both = texts(['slack', 'discord', 'telegram'], locale)
    assert.ok(/slack\.com/.test(both.placeholder) && /discord\.com/.test(both.placeholder), both.placeholder)
    assert.ok(/Slack/.test(both.tip) && /Discord/.test(both.tip), both.tip)
  }
  const dialog = read('src/components/slack/SlackAddDialog.vue')
  assert.ok(dialog.includes(':placeholder="t(linkTexts.placeholderKey)"'))
  assert.ok(dialog.includes(`<InfoTip :text="linkTexts.tipKeys.map((k) => t(k)).join('\\n')" />`))
  assert.ok(!dialog.includes("t('slackThread.add.urlPlaceholder')"), 'no fixed Slack placeholder left')
})

test('the empty list hint names the sources that are on', () => {
  const hint = (src, locale = 'en') => render(locale, { key: emptyHintKey(src), params: {} })
  assert.equal(emptyHintKey(['slack']), 'slackThread.sidebar.emptyHint', 'Slack only: unchanged')
  for (const locale of ['en', 'vi']) {
    assert.ok(/Discord/.test(hint(['discord'], locale)) && !/Slack/.test(hint(['discord'], locale)), locale)
    assert.ok(/Slack/.test(hint(['slack', 'discord'], locale)) && /Discord/.test(hint(['slack', 'discord'], locale)), locale)
    assert.ok(/Telegram/.test(hint(['telegram'], locale)) && !/Slack/.test(hint(['telegram'], locale)), locale)
    assert.ok(!/Discord/.test(hint(['slack', 'telegram'], locale)), locale)
  }
  assert.ok(read('src/components/slack/SlackSidebar.vue').includes("t(emptyHintKey(sources))"))
})

test('the Add dialog asks the Slack-only commands only while Slack is on', () => {
  const dialog = read('src/components/slack/SlackAddDialog.vue')
  assert.ok(dialog.includes("if (slackOn.value) void invoke<boolean>('get_slack_dm_read')"))
  const watcher = dialog.slice(dialog.indexOf('() => props.open'), dialog.indexOf('watch(url'))
  assert.ok(watcher.indexOf('if (!slackOn.value) return') < watcher.indexOf('store.tokenStatus()'), 'no token check with Slack off')
})
