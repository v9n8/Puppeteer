// Unit tests for the Telegram bot channel type (lib/telegramBot.ts + its registry entry).
// Run: node --test src/lib/__tests__/telegramBot.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { botLabel, botProblem, chatActions, recentChains, stateOf, RECENT_CHAINS_MAX } from '../telegramBot.ts'
import { buildChannelRows, channelType, enabledChannelTypes, sourceKey } from '../channelTypes.ts'

const root = new URL('../../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, root), 'utf8')

const prop = (id, effective) => ({
  id, stored: null, effective, locked: false, default: effective, degraded: [], reason_key: null,
})
const tree = ({ slack = false, telegram = false } = {}) => [
  { module: 'integrations', enabled: true, locked: false, props: [prop('integrations.slack', slack), prop('integrations.telegram', telegram)] },
]
const bot = (over = {}) => ({
  id: '123456', username: 'test_bot', hasToken: true, tokenUnreadable: false, storeName: 'Test Store', stopped: false,
  watched: 2, pending: 1, pendingFull: false, lastUpdateAt: '2026-12-20T10:00:00Z', lastError: null, ...over,
})
const chain = (over = {}) => ({ rootId: 1, topicId: null, rootText: 'root', replies: 1, rootDate: 100, lastDate: 100, ...over })

test('registry: telegramBot is a service type with list and validate', () => {
  const t = channelType('telegramBot')
  assert.deepEqual(
    [t.kind, t.source, t.feature, t.labelKey, t.listCommand, t.validateCommand, [...t.consumers]],
    ['service', 'telegram', 'integrations.telegram', 'channels.types.telegramBot', 'list_telegram_bots', 'validate_telegram_bot', ['threads']],
  )
})

test('registry: hidden while integrations.telegram is off', () => {
  assert.ok(!enabledChannelTypes(tree({ slack: true })).some((t) => t.id === 'telegramBot'))
  assert.ok(enabledChannelTypes(tree({ telegram: true })).some((t) => t.id === 'telegramBot'))
})

test('bot row shows @username and noToken', () => {
  const types = enabledChannelTypes(tree({ telegram: true })).filter((t) => t.id === 'telegramBot')
  const rows = buildChannelRows(types, { telegramBot: [bot(), bot({ id: '777', username: 'other_bot', hasToken: false, lastError: 'telegram_no_token' })] })
  assert.deepEqual(rows[0], {
    type: 'telegramBot', id: '123456', label: '@test_bot', team: null, projects: [], allProjects: false, status: 'ready',
    bot: {
      watched: 2, pending: 1, pendingFull: false, lastUpdateAt: '2026-12-20T10:00:00Z', lastError: null,
      tokenUnreadable: false, storeName: 'Test Store',
    },
  })
  assert.deepEqual([rows[1].label, rows[1].status, rows[1].bot.lastError], ['@other_bot', 'noToken', 'telegram_no_token'])
  assert.equal(sourceKey(bot()), '123456')
  assert.equal(botLabel(bot()), '@test_bot')
  // The row never carries a token: there is none in what the list command returns.
  assert.ok(!JSON.stringify(rows).toLowerCase().includes('token":'))
})

test('an unreadable store is not "no token": the row stays ready (Validate allowed) and names the store', () => {
  const types = enabledChannelTypes(tree({ telegram: true })).filter((t) => t.id === 'telegramBot')
  const unreadable = bot({ hasToken: false, tokenUnreadable: true })
  const [row] = buildChannelRows(types, { telegramBot: [unreadable] })
  assert.equal(row.status, 'ready')
  assert.deepEqual(botProblem(row.bot), { code: 'secret_store_unavailable', detail: 'Test Store' })
  // The same error recorded by the poller also gets the store name, not the code.
  assert.deepEqual(botProblem(bot({ lastError: 'secret_store_unavailable' })), { code: 'secret_store_unavailable', detail: 'Test Store' })
  assert.deepEqual(botProblem(bot({ lastError: 'telegram_network' })), { code: 'telegram_network', detail: null })
  assert.equal(botProblem(bot()), null)
})

test('the pending cap reaches the row', () => {
  const types = enabledChannelTypes(tree({ telegram: true })).filter((t) => t.id === 'telegramBot')
  assert.equal(buildChannelRows(types, { telegramBot: [bot({ pending: 100, pendingFull: true })] })[0].bot.pendingFull, true)
})

test('chat actions: pending → watch / ignore; watched → stop watching; ignored → watch', () => {
  assert.deepEqual(chatActions('pending'), ['watch', 'ignore'])
  assert.deepEqual(chatActions('watched'), ['unwatch'])
  assert.deepEqual(chatActions('ignored'), ['watch'])
  assert.deepEqual(['watch', 'unwatch', 'ignore'].map(stateOf), ['watched', 'ignored', 'ignored'])
})

test('recent chains: ≥ 1 reply, newest first, at most 50, first line ≤ 120', () => {
  const list = [
    chain({ rootId: 1, replies: 0, lastDate: 999 }),
    chain({ rootId: 2, lastDate: 200, rootText: '\n  first  line \nsecond' }),
    chain({ rootId: 3, lastDate: 300, rootText: 'x'.repeat(300) }),
    chain({ rootId: 4, lastDate: 400, topicId: 7 }),
    ...Array.from({ length: 60 }, (_, i) => chain({ rootId: 100 + i, lastDate: 10 + i })),
  ]
  const out = recentChains(list, null)
  assert.equal(RECENT_CHAINS_MAX, 50)
  assert.equal(out.length, 50, '62 chains with a reply: the newest 50 are listed')
  assert.equal(recentChains(list.slice(0, 54), null).length, 50, '52 eligible: still 50')
  assert.equal(recentChains(list.slice(0, 51), null).length, 49, '49 eligible: all of them')
  assert.deepEqual(out.slice(0, 2).map((c) => c.rootId), [3, 2])
  assert.ok(!out.some((c) => c.rootId === 1), 'a root without reply is not a chain')
  assert.ok(!out.some((c) => c.rootId === 4), 'other topics stay out')
  assert.equal(out[1].title, 'first line')
  assert.equal([...out[0].title].length, 120)
  assert.deepEqual(recentChains(list, 7).map((c) => c.rootId), [4])
})

test('token: only a password field in the add form, never stored, logged or echoed', () => {
  const add = read('src/components/settings/channels/TelegramBotAdd.vue')
  assert.match(add, /<Input v-model="token" type="password" autocomplete="off"/)
  assert.ok(add.includes("token.value = ''"), 'cleared on success')
  for (const file of [
    'src/components/settings/channels/TelegramBotAdd.vue',
    'src/components/settings/channels/TelegramBotEditor.vue',
    'src/components/slack/TelegramBotThreadAdd.vue',
    'src/lib/telegramBot.ts',
    'src/lib/telegramLink.ts',
  ]) {
    const text = read(file)
    assert.ok(!/localStorage|sessionStorage|console\.|defineStore|v-html/.test(text), file)
    assert.ok(!/\bMac\b|Keychain|Finder/.test(text), file)
  }
})

test('labels: the bot strings exist in en and vi, with no OS name', () => {
  for (const locale of ['en', 'vi']) {
    const channels = JSON.parse(read(`src/i18n/locales/${locale}/channels.json`))
    const thread = JSON.parse(read(`src/i18n/locales/${locale}/slackThread.json`))
    const settings = JSON.parse(read(`src/i18n/locales/${locale}/settings.json`))
    assert.equal(typeof channels.types.telegramBot, 'string', locale)
    for (const k of ['tokenLabel', 'privacyHint', 'pendingFull', 'watch', 'unwatch', 'ignore', 'gapWarning', 'left', 'removeConfirm']) {
      assert.equal(typeof channels.telegramBot[k], 'string', `${locale}: ${k}`)
    }
    for (const k of ['telegram_bot_conflict', 'telegram_no_token', 'telegram_invalid_token', 'telegram_network', 'secret_store_unavailable',
      'telegram_invalid_link', 'telegram_chat_not_watched', 'telegram_message_not_found']) {
      assert.equal(typeof thread.errors[k], 'string', `${locale}: ${k}`)
    }
    assert.ok(thread.errors.secret_store_unavailable.includes('{detail}'), 'the store name comes from the backend')
    // Removing a bot deletes its chat choices; adding it again (an upsert) keeps them.
    assert.ok(!/remove|xoá|xóa/i.test(thread.errors.telegram_no_token), `${locale}: no_token must not advise removing`)
    assert.equal(typeof thread.warnings.telegram_not_watched, 'string')
    assert.equal(typeof thread.telegram.fromBot, 'string')
    assert.equal(typeof settings.backup.sections.channelBots, 'string')
    const all = JSON.stringify([channels.telegramBot, thread.errors, thread.telegram])
    assert.ok(!/\bMac\b|Keychain|Finder/.test(all), locale)
  }
})
