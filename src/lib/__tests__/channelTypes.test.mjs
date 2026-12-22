// Unit tests for lib/channelTypes.ts (Settings → Channels registry + list).
// Run: node --test src/lib/__tests__/channelTypes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  CHANNEL_TYPES, isChannelTypeId, channelType, enabledChannelTypes, buildChannelRows, filterChannelRows,
  effectiveChannelFilter, showsTypeFilter, projectsLine, channelListState,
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
  },
}

test('registry: exactly slack, with a list and a validate command and a consumer', () => {
  assert.deepEqual(CHANNEL_TYPES.map((t) => t.id), ['slack'])
  for (const t of CHANNEL_TYPES) {
    assert.ok(t.consumers.length >= 1, `${t.id} has no consumer`)
    assert.ok(['slack', 'discord', 'telegram'].includes(t.source), t.id)
  }
  assert.ok(isChannelTypeId('slack'))
  assert.ok(!isChannelTypeId('telegram'), 'not registered before it has code')
})

test('registry: list and validate commands are registered Tauri commands the screen calls', () => {
  const lib = read('src-tauri/src/handlers.rs')
  const handler = lib.slice(lib.indexOf('generate_handler!['))
  const commands = read('src-tauri/src/commands/slack_threads.rs')
  const screen = read('src/components/settings/ChannelsSettings.vue')
  for (const t of CHANNEL_TYPES) {
    for (const cmd of [t.listCommand, t.validateCommand]) {
      assert.match(handler, new RegExp(`\\b${cmd},`), `${cmd} not in generate_handler`)
      assert.match(commands, new RegExp(`#\\[tauri::command\\]\\s*pub async fn ${cmd}\\(`), `${cmd} is not a Tauri command`)
    }
  }
  assert.ok(screen.includes('channelType(id).listCommand'), 'the screen lists through the registry')
  assert.ok(screen.includes('channelType(row.type).validateCommand'), 'the screen validates through the registry')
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
  // Telegram / Discord on but not registered: no type, no picker entry, no filter option.
  assert.deepEqual(enabledChannelTypes(tree({ telegram: true })).map((t) => t.id), [])
  assert.deepEqual(enabledChannelTypes(tree({ discord: true })).map((t) => t.id), [])
  const both = enabledChannelTypes(tree({ slack: true, telegram: true }))
  assert.deepEqual(both.map((t) => t.id), ['slack'])
  assert.equal(showsTypeFilter(both), false, 'one type: no filter')
  assert.equal(showsTypeFilter([...both, { ...both[0], id: 'other' }]), true)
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
