// Unit tests for lib/telegramImport.ts (the Telegram export import dialog).
// Run: node --test src/lib/__tests__/telegramImport.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  FIRST_LINE_MAX, firstLine, visibleChains, sortChains, chatForPeer, peerOfChannelId, importArgs,
} from '../telegramImport.ts'

const root = new URL('../../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, root), 'utf8')

const chain = (over = {}) => ({ rootId: 1, topicId: null, rootText: 'root', replies: 1, rootDate: 100, lastDate: 100, ...over })

test('first line is plain and at most 120 chars', () => {
  assert.equal(FIRST_LINE_MAX, 120)
  assert.equal(firstLine('\n\n  Hello   there \nsecond line'), 'Hello there')
  const long = 'x'.repeat(300)
  assert.equal([...firstLine(long)].length, 120)
  assert.ok(firstLine(long).endsWith('…'))
  assert.equal(firstLine('a'.repeat(120)), 'a'.repeat(120))
  // Code points, not UTF-16 units: an emoji is never cut in half.
  const emoji = firstLine('👨‍👩‍👧'.repeat(100))
  assert.ok([...emoji].length <= 120)
  assert.equal(firstLine('<!channel> & <b>'), '<!channel> & <b>', 'plain text, shown with {{ }}')
  assert.equal(firstLine(''), '')
})

test('only roots with replies, newest activity first', () => {
  const chains = [
    chain({ rootId: 1, replies: 0, lastDate: 900 }),
    chain({ rootId: 2, replies: 2, lastDate: 300 }),
    chain({ rootId: 3, replies: 1, lastDate: 500 }),
    chain({ rootId: 4, replies: 5, lastDate: 300 }),
    chain({ rootId: 5, replies: 3, lastDate: 800, topicId: 7 }),
  ]
  assert.deepEqual(sortChains(visibleChains(chains, null)).map((c) => c.rootId), [3, 4, 2])
  assert.deepEqual(visibleChains(chains, 7).map((c) => c.rootId), [5])
  assert.deepEqual(visibleChains([], null), [])
})

test('pre-selects the chat of a Channels row', () => {
  const chats = [{ key: 'tg:1', peer: '1', name: 'A' }, { key: 'tg:2', peer: '2', name: 'B' }]
  assert.equal(chatForPeer(chats, 'tg:2')?.name, 'B')
  assert.equal(chatForPeer(chats, 'tg:9'), null, 'the file does not have it')
  assert.equal(chatForPeer(chats, null), null)
  assert.equal(peerOfChannelId('tg:2'), 'tg:2')
  assert.equal(peerOfChannelId('tg:2:15'), 'tg:2')
  assert.equal(peerOfChannelId('C0123'), null)
  assert.equal(peerOfChannelId(null), null)
})

test('import arguments: chains or a whole topic', () => {
  const base = { path: 'C:\\Users\\u\\Downloads\\Telegram Desktop\\result.json', chat: { peer: '1' }, projectId: null }
  assert.deepEqual(importArgs({ ...base, topicId: null, roots: new Set([3, 4]), wholeTopic: false }), {
    path: base.path, peer: '1', topicId: null, roots: [3, 4], wholeTopic: false, projectId: null,
  })
  assert.deepEqual(importArgs({ ...base, topicId: 7, roots: [3], wholeTopic: true }).roots, [])
  assert.equal(importArgs({ ...base, topicId: null, roots: [], wholeTopic: true }).wholeTopic, false, 'no topic, no whole topic')
})

test('dialog: native picker starts in Downloads, filtered to .json; untrusted text never as HTML', () => {
  const panel = read('src/components/slack/TelegramImportPanel.vue')
  assert.ok(panel.includes('defaultPath: await downloadDir()'))
  assert.ok(panel.includes("extensions: ['json']"))
  assert.ok(!panel.includes('v-html'))
  assert.ok(!read('src/components/settings/channels/TelegramImportEditor.vue').includes('v-html'))
})

test('strings: every Telegram key exists in en and vi, with no Mac-only words', () => {
  const keys = [
    'telegram.import', 'telegram.pickFile', 'telegram.pickChat', 'telegram.pickTopic', 'telegram.wholeTopic',
    'telegram.replies', 'telegram.importN', 'telegram.reimport', 'telegram.skipped', 'telegram.noChains',
    'errors.telegram_bad_file', 'errors.telegram_too_large', 'errors.telegram_read_failed',
    'errors.telegram_file_changed', 'errors.reimport_required',
  ]
  for (const locale of ['en', 'vi']) {
    const msgs = JSON.parse(read(`src/i18n/locales/${locale}/slackThread.json`))
    const channels = JSON.parse(read(`src/i18n/locales/${locale}/channels.json`))
    for (const key of keys) {
      const v = key.split('.').reduce((o, k) => o?.[k], msgs)
      assert.equal(typeof v, 'string', `${locale}: slackThread.${key}`)
      assert.ok(!/\b(Mac|Finder|Keychain)\b/.test(v), `${locale}: ${key}`)
    }
    for (const key of ['types.telegramImport', 'types.telegram', 'telegram.threads', 'telegram.lastImport']) {
      assert.equal(typeof key.split('.').reduce((o, k) => o?.[k], channels), 'string', `${locale}: channels.${key}`)
    }
  }
  assert.equal(JSON.parse(read('src/i18n/locales/vi/slackThread.json')).telegram.import, 'Nhập từ Telegram')
  const en = JSON.parse(read('src/i18n/locales/en/slackThread.json')).telegram
  assert.equal(en.import, 'Import from Telegram')
  // Counted strings have a singular form in en.
  for (const key of ['replies', 'importN', 'skipped', 'imported']) assert.ok(en[key].includes(' | '), key)
  assert.ok(read('src/components/slack/TelegramImportPanel.vue').includes("t('slackThread.telegram.skipped', file.skipped)"))
  for (const locale of ['en', 'vi']) {
    assert.equal(JSON.parse(read(`src/i18n/locales/${locale}/channels.json`)).telegram.addHelp, undefined, 'no unused key')
  }
})
