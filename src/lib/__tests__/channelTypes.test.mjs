// Unit tests for lib/channelTypes.ts (Settings → Channels registry + list).
// Run: node --test src/lib/__tests__/channelTypes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  CHANNEL_TYPES, isChannelTypeId, channelType, enabledChannelTypes, buildChannelRows, filterChannelRows,
  effectiveChannelFilter, showsTypeFilter, projectsLine, channelListState, sourceKey,
} from '../channelTypes.ts'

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

// Proof that each declared consumer really reads that type's sources: [file, text it contains].
const EVIDENCE = {
  threads: {
    slack: [['src/components/slack/SlackThreadsPane.vue', 'useSlackThreadsStore'], ['src-tauri/src/slack_threads/token.rs', 'SLACK_MCP_XOXP_TOKEN']],
    discord: [
      ['src/stores/slackThreads.ts', "invoke<AddSlackThreadResult>('add_discord_thread'"],
      ['src-tauri/src/commands/discord_bot.rs', 'pub async fn add_discord_thread('],
      ['src-tauri/src/slack_threads/job.rs', '"discord" =>'],
    ],
    telegramImport: [
      ['src/components/slack/TelegramImportPanel.vue', "invoke<AddSlackThreadResult[]>('telegram_export_import'"],
      ['src-tauri/src/commands/telegram_import.rs', 'pub async fn telegram_export_import('],
    ],
    telegramBot: [
      ['src/components/slack/TelegramBotThreadAdd.vue', "invoke<AddSlackThreadResult>('add_telegram_bot_thread'"],
      ['src-tauri/src/commands/telegram_bots.rs', 'pub async fn add_telegram_bot_thread('],
    ],
  },
}

test('registry: slack, discord, the Telegram import and bot, each with a list command and a consumer', () => {
  assert.deepEqual(CHANNEL_TYPES.map((t) => t.id), ['slack', 'discord', 'telegramImport', 'telegramBot'])
  for (const t of CHANNEL_TYPES) {
    assert.ok(t.consumers.length >= 1, `${t.id} has no consumer`)
    assert.ok(['slack', 'discord', 'telegram'].includes(t.source), t.id)
    assert.ok(t.listCommand, `${t.id} has no list command`)
  }
  assert.ok(isChannelTypeId('slack') && isChannelTypeId('telegramImport'))
  assert.ok(!isChannelTypeId('telegram'), 'a source is not a type')
  const dc = channelType('discord')
  assert.deepEqual(
    [dc.source, dc.feature, dc.kind, dc.listCommand, dc.validateCommand, dc.labelKey],
    ['discord', 'integrations.discord', 'service', 'list_discord_bots', 'validate_discord_bot', 'channels.types.discord'],
  )
  const tg = channelType('telegramImport')
  assert.deepEqual([tg.source, tg.feature, tg.labelKey], ['telegram', 'integrations.telegram', 'channels.types.telegramImport'])
})

test('add menu: an import type is offered as its action ("Import from Telegram")', () => {
  assert.equal(channelType('telegramImport').addLabelKey, 'slackThread.telegram.import')
  assert.equal(channelType('slack').addLabelKey, undefined, 'a service type is offered by its name')
  assert.ok(read('src/components/settings/ChannelsSettings.vue').includes('t(def.addLabelKey ?? def.labelKey)'))
})

test('registry: import kind may have no validate command', () => {
  for (const t of CHANNEL_TYPES) {
    assert.ok(['service', 'import'].includes(t.kind), t.id)
    // A service type is valid only with a real validate command; an empty one is for imports only.
    if (t.kind === 'service') assert.ok(t.validateCommand.length > 0, `${t.id}: a service type needs Validate`)
    else assert.equal(t.validateCommand, '', `${t.id}: an import type has nothing to validate`)
  }
  assert.equal(channelType('slack').kind, 'service')
  assert.equal(channelType('telegramImport').kind, 'import')
})

test('registry: list and validate commands are registered Tauri commands the screen calls', () => {
  const lib = read('src-tauri/src/handlers.rs')
  const handler = lib.slice(lib.indexOf('generate_handler!['))
  const commands = ['slack_threads', 'telegram_import', 'telegram_bots', 'discord_bot'].map((f) => read(`src-tauri/src/commands/${f}.rs`)).join('\n')
  const screen = read('src/components/settings/ChannelsSettings.vue')
  for (const t of CHANNEL_TYPES) {
    for (const cmd of [t.listCommand, t.validateCommand].filter(Boolean)) {
      assert.match(handler, new RegExp(`\\b${cmd},`), `${cmd} not in generate_handler`)
      assert.match(commands, new RegExp(`#\\[tauri::command\\]\\s*pub async fn ${cmd}\\(`), `${cmd} is not a Tauri command`)
    }
  }
  assert.ok(screen.includes('channelType(id).listCommand'), 'the screen lists through the registry')
  assert.ok(screen.includes('channelType(row.type).validateCommand'), 'the screen validates through the registry')
  assert.ok(screen.includes(`v-if="channelType(row.type).kind !== 'import'"`), 'no Validate on an import row')
})

test('registry: every declared consumer is backed by code that reads the sources', () => {
  for (const t of CHANNEL_TYPES) {
    for (const c of t.consumers) {
      const proof = EVIDENCE[c]?.[t.id]
      assert.ok(proof?.length, `no evidence for ${t.id} → ${c}`)
      for (const [file, text] of proof) assert.ok(read(file).includes(text), `${file} lacks ${text}`)
    }
  }
})

test('registry: imports nothing but lucide and the feature gate (runs under node --test)', () => {
  const imports = [...read('src/lib/channelTypes.ts').matchAll(/from '([^']+)'/g)].map((m) => m[1])
  assert.deepEqual([...new Set(imports)].sort(), ['./featureGate.ts', 'lucide-vue-next'])
})

test('enabled types: only registered types whose feature is on', () => {
  assert.deepEqual(enabledChannelTypes(tree({ slack: true })).map((t) => t.id), ['slack'])
  assert.deepEqual(enabledChannelTypes(tree()).map((t) => t.id), [])
  assert.deepEqual(enabledChannelTypes(tree({ discord: true })).map((t) => t.id), ['discord'])
  // Discord off: no Discord type, picker entry or filter option.
  assert.ok(!enabledChannelTypes(tree({ slack: true, telegram: true })).some((t) => t.source === 'discord'))
  const both = enabledChannelTypes(tree({ slack: true, telegram: true }))
  assert.deepEqual(both.map((t) => t.id), ['slack', 'telegramImport', 'telegramBot'])
  assert.equal(showsTypeFilter(both), true)
  assert.equal(showsTypeFilter(enabledChannelTypes(tree({ slack: true }))), false, 'one type: no filter')
})

test('registry: telegram import hidden while integrations.telegram is off', () => {
  assert.deepEqual(enabledChannelTypes(tree({ telegram: true })).map((t) => t.id), ['telegramImport', 'telegramBot'])
  assert.ok(!enabledChannelTypes(tree({ slack: true })).some((t) => t.source === 'telegram'))
  assert.ok(!enabledChannelTypes(tree({ discord: true })).some((t) => t.source === 'telegram'))
})

const src = (over = {}) => ({
  serverId: 's1', serverName: 'slack-a', enabled: true, hasToken: true, team: null,
  projects: [{ id: 'p1', name: 'proj' }, { id: 'p2', name: 'proj2' }], allProjects: false, ...over,
})

test('rows: status from the switch and the token, projects as names', () => {
  const types = enabledChannelTypes(tree({ slack: true }))
  const rows = buildChannelRows(types, {
    slack: [src(), src({ serverId: 's2', enabled: false }), src({ serverId: 's3', hasToken: false, team: 'Malme' })],
  })
  assert.deepEqual(rows.map((r) => [r.id, r.status]), [['s1', 'ready'], ['s2', 'off'], ['s3', 'noToken']])
  assert.deepEqual(rows[0], {
    type: 'slack', id: 's1', label: 'slack-a', team: null, projects: ['proj', 'proj2'], allProjects: false, status: 'ready',
  })
  assert.equal(rows[2].team, 'Malme')
  // A type switched off lists nothing, even with sources loaded.
  assert.deepEqual(buildChannelRows([], { slack: [src()] }), [])
})

test('rows: an imported chat is a row with its thread count and last import, keyed tg:<peer>', () => {
  const types = enabledChannelTypes(tree({ telegram: true }))
  const chats = [
    { key: 'tg:1', name: 'Chat A', threadCount: 3, lastImportAt: '2026-12-03T00:00:00Z' },
    { key: 'tg:2', name: 'Chat B', threadCount: 1, lastImportAt: null },
  ]
  const rows = buildChannelRows(types, { telegramImport: chats })
  assert.deepEqual(rows[0], {
    type: 'telegramImport', id: 'tg:1', label: 'Chat A', team: null, projects: [], allProjects: false, status: 'ready',
    threadCount: 3, lastImportAt: '2026-12-03T00:00:00Z',
  })
  assert.deepEqual(rows.map((r) => [r.id, r.threadCount]), [['tg:1', 3], ['tg:2', 1]])
  assert.equal(sourceKey(chats[1]), 'tg:2')
  assert.equal(sourceKey(src()), 's1')
})

test('rows: projects line reads all, none or the names', () => {
  assert.deepEqual(projectsLine({ projects: ['a', 'b'], allProjects: true }), { key: 'channels.slack.allProjects' })
  assert.deepEqual(projectsLine({ projects: [], allProjects: false }), { key: 'channels.slack.noProject' })
  assert.deepEqual(projectsLine({ projects: ['proj', 'proj2'], allProjects: false }), { key: 'channels.slack.projects', list: 'proj, proj2' })
})

test('filter: a type that is off or unknown falls back to all', () => {
  const types = enabledChannelTypes(tree({ slack: true }))
  assert.equal(effectiveChannelFilter('slack', types), 'slack')
  assert.equal(effectiveChannelFilter('bogus', types), 'all')
  assert.equal(effectiveChannelFilter('slack', []), 'all')
  const rows = buildChannelRows(types, { slack: [src()] })
  assert.equal(filterChannelRows(rows, 'all').length, 1)
  assert.equal(filterChannelRows(rows, 'slack').length, 1)
  assert.equal(channelType('slack').feature, 'integrations.slack')
})

test('list state: the empty hint only once every list answered with nothing', () => {
  const types = enabledChannelTypes(tree({ slack: true }))
  assert.equal(channelListState([], {}, {}, 0), 'noSource')
  assert.equal(channelListState(types, {}, {}, 0), 'loading', 'before the first answer')
  assert.equal(channelListState(types, { slack: true }, { slack: 'boom' }, 0), 'error', 'a failed list is not "no channels"')
  assert.equal(channelListState(types, { slack: true }, {}, 0), 'empty')
  assert.equal(channelListState(types, { slack: true }, { slack: 'boom' }, 2), 'rows', 'a failed refresh keeps the rows')
})

test('screens: list failures, the DM fallback and the ?type= reset are wired', () => {
  const screen = read('src/components/settings/ChannelsSettings.vue')
  assert.ok(screen.includes('channelListState(types.value, loaded.value, failed.value'), 'the list area follows channelListState')
  assert.ok(!screen.includes('console.warn'), 'a failed list is shown, not only logged')
  assert.ok(screen.includes("watch(() => types.value.map((d) => d.id).join('|')"), 'lists again only when the types change')
  assert.match(read('src/components/settings/channels/SlackChannelEditor.vue'), /<p v-else [^>]*>\{\{ t\('mcp\.slackDm\.status\.unknown'\) \}\}/)
  assert.ok(read('src/views/SettingsView.vue').includes("if (p.section === 'channels') channelsFilter.value = p.channelsFilter ?? 'all'"))
})

test('labels: every channels.* key the registry and screens use exists in en and vi', () => {
  const files = [
    'src/lib/channelTypes.ts',
    'src/components/settings/ChannelsSettings.vue',
    'src/components/settings/channels/SlackChannelEditor.vue',
    'src/components/settings/channels/SlackChannelAdd.vue',
    'src/components/settings/channels/TelegramImportEditor.vue',
    'src/components/settings/channels/TelegramBotEditor.vue',
    'src/components/settings/channels/TelegramBotAdd.vue',
    'src/components/settings/channels/DiscordBotEditor.vue',
    'src/components/slack/ThreadsNoSource.vue',
    'src/lib/settingsSections.ts',
  ]
  const used = new Set(files.flatMap((f) => [...read(f).matchAll(/'(channels\.[\w.]+)'/g)].map((m) => m[1])))
  assert.ok(used.size >= 10, [...used].join(', '))
  for (const locale of ['en', 'vi']) {
    const msgs = JSON.parse(read(`src/i18n/locales/${locale}/channels.json`))
    for (const key of used) {
      const v = key.split('.').slice(1).reduce((o, k) => o?.[k], msgs)
      assert.equal(typeof v, 'string', `${locale}: ${key}`)
    }
  }
})

const discordBot = (over = {}) => ({
  id: '900000000000000001', name: 'reader', hasToken: true, tokenUnreadable: false, storeName: 'the OS secret store',
  guildCount: 3, guildsMore: false, intentOn: true, lastError: null, checkedAt: null, ...over,
})

test('rows: the Discord bot reads noToken / ready, its servers, and its intent as a problem code', () => {
  const types = enabledChannelTypes(tree({ discord: true }))
  const [row] = buildChannelRows(types, { discord: [discordBot()] })
  assert.deepEqual(row, {
    type: 'discord', id: '900000000000000001', label: 'reader', team: null, projects: [], allProjects: false, status: 'ready',
    discord: { guildCount: 3, guildsMore: false, tokenUnreadable: false, storeName: 'the OS secret store', lastError: null },
  })
  assert.equal(sourceKey(discordBot()), '900000000000000001')
  const rows = buildChannelRows(types, {
    discord: [
      discordBot({ hasToken: false }),
      discordBot({ hasToken: false, tokenUnreadable: true }),
      discordBot({ intentOn: false }),
      discordBot({ intentOn: false, lastError: 'discord_invalid_token' }),
    ],
  })
  assert.deepEqual(rows.map((r) => r.status), ['noToken', 'ready', 'ready', 'ready'])
  assert.deepEqual(rows.map((r) => r.discord.lastError), [null, null, 'content_intent_off', 'discord_invalid_token'])
  const screen = read('src/components/settings/ChannelsSettings.vue')
  assert.ok(screen.includes('discord: { edit: DiscordBotEditor, add: DiscordBotEditor }'), 'one editor adds and edits the bot')
  assert.ok(screen.includes('const bot = row.bot ?? row.discord'), 'the row warns on the Discord problem')
})

test('the Discord editor keeps the token in a password field and never echoes it', () => {
  const editor = read('src/components/settings/channels/DiscordBotEditor.vue')
  assert.ok(editor.includes('type="password" autocomplete="off"'))
  assert.ok(editor.includes("invoke('set_discord_bot_token', { token: token.value })"))
  assert.ok(editor.includes("token.value = ''"), 'cleared on success')
  assert.ok(!/localStorage|sessionStorage|console\.|defineStore|v-html/.test(editor))
  assert.ok(editor.includes("t('channels.discord.readOnly')"))
})

test('the Discord server count is a plural: "1 server", "3 servers"', () => {
  const en = JSON.parse(read('src/i18n/locales/en/channels.json')).discord.servers
  const [one, many] = en.split(' | ')
  assert.deepEqual([one.replace('{n}', 1), many.replace('{n}', 3)], ['1 server', '3 servers'])
  assert.ok(read('src/components/settings/ChannelsSettings.vue').includes("t('channels.discord.servers', { n: d.guildCount }, d.guildCount)"))
  assert.ok(read('src/components/settings/channels/DiscordBotEditor.vue').includes("t('channels.discord.servers', { n: s.guildCount }, s.guildCount)"))
})
