// Unit tests for lib/mcpRows.ts (MCP servers screen: rows, filters, form).
// Run: node --test src/lib/__tests__/mcpRows.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  GROUP_BUILTIN,
  MCP_CATALOG,
  availableCatalog,
  blankForm,
  builtinRow,
  catalogEnv,
  catalogEnvKeys,
  catalogRow,
  copyName,
  duplicateForm,
  formFromPasted,
  formFromServer,
  formPayload,
  formSnapshot,
  markBlankRows,
  groupMcpRows,
  mcpRowType,
  matchesMcpRow,
  parseArgs,
  serverLine,
  serverRow,
  setupTargetFor,
  toSecretEntries,
  validateForm,
  validateHintedValues,
  validateTarget,
} from '../mcpRows.ts'

const fs = {
  id: 'a1',
  name: 'filesystem',
  description: 'Local files',
  transport: 'stdio',
  command: 'npx',
  args: ['-y', '@modelcontextprotocol/server-filesystem'],
  url: null,
  env_keys: ['ROOT'],
  header_keys: [],
  enabled: true,
}
const remote = {
  id: 'b2',
  name: 'context',
  description: '',
  transport: 'http',
  command: null,
  args: [],
  url: 'https://mcp.example.com/mcp',
  env_keys: [],
  header_keys: ['Authorization'],
  enabled: false,
}

const labels = { builtin: 'Built-in', transport: (t) => t.toUpperCase() }

test('serverLine joins command + args, or shows the URL', () => {
  assert.equal(serverLine(fs), 'npx -y @modelcontextprotocol/server-filesystem')
  assert.equal(serverLine(remote), 'https://mcp.example.com/mcp')
  assert.equal(serverLine({ transport: 'stdio', command: null, args: [], url: null }), '')
})

test('availableCatalog hides names already taken', () => {
  const left = availableCatalog(MCP_CATALOG, [{ name: 'context7' }])
  assert.equal(left.length, MCP_CATALOG.length - 1)
  assert.ok(!left.some((c) => c.name === 'context7'))
})

test('MCP_CATALOG lists everyday work channels first', () => {
  assert.deepEqual(MCP_CATALOG.slice(0, 4).map((c) => c.name), ['telegram', 'slack', 'discord', 'chrome-devtools'])
  const discord = MCP_CATALOG.find((c) => c.name === 'discord')
  assert.deepEqual(discord.args, ['-y', 'mcp-discord@latest'])
  assert.deepEqual(discord.env, ['DISCORD_TOKEN'])
})

test('catalogEnv prefills non-secret defaults and leaves secrets blank', () => {
  const telegram = MCP_CATALOG.find((c) => c.name === 'telegram')
  assert.deepEqual(catalogEnv(telegram), [
    { key: 'TELEGRAM_API_ID', value: '' },
    { key: 'TELEGRAM_API_HASH', value: '' },
    { key: 'MCP_TELEGRAM_READONLY', value: '1' },
  ])
  assert.deepEqual(catalogEnv(MCP_CATALOG.find((c) => c.name === 'context7')), [])
})

test('catalogEnvKeys keeps preset values out of the secrets to fill in', () => {
  assert.deepEqual(catalogEnvKeys(MCP_CATALOG.find((c) => c.name === 'telegram')), {
    secrets: ['TELEGRAM_API_ID', 'TELEGRAM_API_HASH'],
    presets: ['MCP_TELEGRAM_READONLY=1'],
  })
  assert.deepEqual(catalogEnvKeys(MCP_CATALOG.find((c) => c.name === 'discord')), { secrets: ['DISCORD_TOKEN'], presets: [] })
  assert.deepEqual(catalogEnvKeys(MCP_CATALOG.find((c) => c.name === 'context7')), { secrets: [], presets: [] })
})

test('matchesMcpRow searches name/line/description', () => {
  const on = serverRow(fs)
  const off = serverRow(remote)
  assert.equal(matchesMcpRow(on, 'server-filesystem'), true)
  assert.equal(matchesMcpRow(on, 'LOCAL npx'), true)
  assert.equal(matchesMcpRow(off, 'example.com'), true)
  assert.equal(matchesMcpRow(on, 'sora'), false)
  assert.equal(matchesMcpRow(catalogRow(MCP_CATALOG[0]), ''), true)
})

test('builtin rows count as enabled only when active', () => {
  const active = builtinRow({ name: 'puppeteer', tools: 'mcp__puppeteer__*', tone: 'success' }, 'd')
  const setup = builtinRow({ name: 'google', tools: 'mcp__google__*', tone: 'warning' }, 'g')
  assert.equal(active.id, 'builtin:puppeteer')
  assert.equal(active.enabled, true)
  assert.equal(setup.enabled, false)
})

test('groupMcpRows: built-in first, transports in fixed order, catalog left to Suggestions', () => {
  const sse = { ...serverRow(remote), id: 'c3', transport: 'sse' }
  const rows = [
    catalogRow(MCP_CATALOG.find((c) => c.name === 'context7')),
    sse,
    serverRow(remote),
    serverRow(fs),
    builtinRow({ name: 'puppeteer', tools: 'mcp__puppeteer__*', tone: 'success' }, ''),
  ]
  assert.deepEqual(
    groupMcpRows(rows, labels).map((g) => [g.key, g.label, g.rows.map((r) => r.id)]),
    [
      [GROUP_BUILTIN, 'Built-in', ['builtin:puppeteer']],
      ['stdio', 'STDIO', ['a1']],
      ['http', 'HTTP', ['b2']],
      ['sse', 'SSE', ['c3']],
    ],
  )
  assert.deepEqual(groupMcpRows([serverRow(fs)], labels).map((g) => g.key), ['stdio'])
})

test('a claude.ai connector shows its claude.ai name and sits in its own folder after sse', () => {
  const slack = {
    id: 'k1',
    name: 'claude_ai_Slack-global',
    description: 'claude.ai Slack',
    transport: 'claudeai',
    command: null,
    args: [],
    url: null,
    enabled: false,
  }
  const row = serverRow(slack)
  assert.equal(row.line, 'claude.ai Slack')
  assert.equal(mcpRowType(row), 'claudeai')
  assert.deepEqual(
    groupMcpRows([row, serverRow(fs)], labels).map((g) => [g.key, g.label, g.rows.map((r) => r.id)]),
    [
      ['stdio', 'STDIO', ['a1']],
      ['claudeai', 'CLAUDEAI', ['k1']],
    ],
  )
})

test('formFromServer marks stored secrets as existing with no value', () => {
  const form = formFromServer(fs)
  assert.equal(form.argsText, '-y\n@modelcontextprotocol/server-filesystem')
  assert.deepEqual(form.envRows, [{ key: 'ROOT', value: '', existing: true }])
  assert.deepEqual(formFromServer(remote).headerRows, [{ key: 'Authorization', value: '', existing: true }])
})

test('markBlankRows unmarks only the keys saved without a value', () => {
  const form = formFromServer({ ...fs, env_keys: ['EMPTY', 'FILLED'], header_keys: ['Authorization'] })
  const marked = markBlankRows(form, { env: ['EMPTY'], headers: ['Authorization'] })
  assert.deepEqual(marked.envRows, [
    { key: 'EMPTY', value: '', existing: false },
    { key: 'FILLED', value: '', existing: true },
  ])
  assert.deepEqual(marked.headerRows, [{ key: 'Authorization', value: '', existing: false }])
  // A blank key left blank is sent with an empty value, a stored one is kept.
  assert.deepEqual(toSecretEntries(marked.envRows), [{ key: 'EMPTY', value: '' }, { key: 'FILLED' }])
  assert.deepEqual(markBlankRows(form, { env: [], headers: [] }), form)
})

test('toSecretEntries keeps stored values when left blank', () => {
  assert.deepEqual(
    toSecretEntries([
      { key: ' KEEP ', value: '', existing: true },
      { key: 'NEW', value: 's3cret', existing: false },
      { key: 'CHANGED', value: 'x', existing: true },
      { key: '  ', value: 'ignored', existing: false },
    ]),
    [{ key: 'KEEP' }, { key: 'NEW', value: 's3cret' }, { key: 'CHANGED', value: 'x' }],
  )
})

test('parseArgs drops blank lines and trims', () => {
  assert.deepEqual(parseArgs(' -y \n\n pkg \n'), ['-y', 'pkg'])
})

test('formPayload sends only the transport-relevant fields', () => {
  const stdio = formPayload({ ...formFromServer(fs), url: 'https://left.over' })
  assert.equal(stdio.url, null)
  assert.deepEqual(stdio.args, ['-y', '@modelcontextprotocol/server-filesystem'])
  assert.deepEqual(stdio.env, [{ key: 'ROOT' }])
  const http = formPayload({ ...formFromServer(remote), command: 'npx', argsText: 'x' })
  assert.equal(http.command, null)
  assert.deepEqual(http.args, [])
  assert.deepEqual(http.env, [])
  assert.deepEqual(http.headers, [{ key: 'Authorization' }])
})

test('validateForm reports the first problem as an i18n key', () => {
  const ok = formFromServer(fs)
  assert.equal(validateForm(ok), null)
  assert.deepEqual(validateForm({ ...ok, name: ' ' }), { key: 'nameRequired' })
  assert.deepEqual(validateForm({ ...ok, name: 'bad name' }), { key: 'nameFormat' })
  assert.deepEqual(validateForm({ ...ok, command: '' }), { key: 'commandRequired' })
  assert.deepEqual(validateForm({ ...formFromServer(remote), url: '' }), {
    key: 'urlRequired',
    params: { transport: 'http' },
  })
  assert.deepEqual(validateForm({ ...ok, envRows: [{ key: '', value: '', existing: false }] }), { key: 'keyEmpty' })
  const dup = [
    { key: 'A', value: '', existing: true },
    { key: 'A ', value: '1', existing: false },
  ]
  assert.deepEqual(validateForm({ ...ok, envRows: dup }), { key: 'duplicateKey', params: { key: 'A' } })
  // Header rows are ignored for stdio (and env rows for http).
  assert.equal(validateForm({ ...ok, headerRows: dup }), null)
  assert.equal(validateTarget({ transport: 'sse', command: '', url: 'https://x' }), null)
})

test('duplicateForm drops secret values and copyName avoids collisions', () => {
  const copy = duplicateForm(formFromServer(fs), 'filesystem-copy')
  assert.equal(copy.name, 'filesystem-copy')
  assert.deepEqual(copy.envRows, [{ key: 'ROOT', value: '', existing: false }])
  assert.equal(copyName('fs', ['fs']), 'fs-copy')
  assert.equal(copyName('fs', ['fs', 'fs-copy', 'fs-copy-2']), 'fs-copy-3')
})

test('formSnapshot tracks edits and optionally the enabled switch', () => {
  const a = formFromServer(fs)
  const b = { ...a, enabled: false }
  assert.equal(formSnapshot(a, false), formSnapshot(b, false))
  assert.notEqual(formSnapshot(a, true), formSnapshot(b, true))
  assert.notEqual(formSnapshot(blankForm(), true), formSnapshot({ ...blankForm(), name: 'x' }, true))
})

test('mcpRowType maps rows to their sidebar folder', () => {
  const builtin = { id: 'builtin:puppeteer', kind: 'builtin', transport: 'stdio' }
  const catalog = { id: 'catalog:x', kind: 'catalog', transport: 'http' }
  const server = { id: 's1', kind: 'server', transport: 'sse' }
  assert.deepEqual([builtin, catalog, server].map(mcpRowType), ['builtin', 'catalog', 'sse'])
})

test('formFromPasted keeps values and hints, and renames a taken name', () => {
  const pasted = {
    name: 'pms',
    transport: 'http',
    command: null,
    args: [],
    url: 'https://pms.example.com/mcp',
    env: [],
    headers: [{ key: 'Authorization', value: '', hint: 'Bearer …' }, { key: 'X-Team', value: 'sora', hint: null }],
  }
  const form = formFromPasted(pasted, ['pms', 'pms-2'])
  assert.equal(form.name, 'pms-3')
  assert.equal(form.url, 'https://pms.example.com/mcp')
  assert.deepEqual(form.headerRows, [
    { key: 'Authorization', value: '', existing: false, hint: 'Bearer …' },
    { key: 'X-Team', value: 'sora', existing: false },
  ])
  assert.deepEqual(formPayload(form).headers, [{ key: 'Authorization', value: '' }, { key: 'X-Team', value: 'sora' }])
  const stdio = formFromPasted({ ...pasted, transport: 'stdio', command: 'npx', args: ['-y', 'pkg'], url: null, headers: [] }, [])
  assert.equal(stdio.name, 'pms')
  assert.equal(stdio.argsText, '-y\npkg')
})

test('a blank value with a hint blocks Save and Test until filled', () => {
  const form = {
    ...blankForm(),
    name: 'pms',
    transport: 'http',
    url: 'https://pms.example.com/mcp',
    headerRows: [{ key: 'Authorization', value: '', existing: false, hint: 'Bearer …' }],
  }
  const want = { key: 'valueRequired', params: { key: 'Authorization', hint: 'Bearer …' } }
  assert.deepEqual(validateHintedValues(form), want)
  assert.deepEqual(validateForm(form), want)
  form.headerRows[0].value = 'Bearer t0k'
  assert.equal(validateForm(form), null)
  // Only the transport's own rows count, as in the payload.
  assert.equal(validateHintedValues({ ...form, transport: 'stdio', envRows: [] }), null)
})

test('setupTargetFor takes the default model and default account of the engine', () => {
  const models = { claude: 'claude-sonnet-4-6', codex: '' }
  const accounts = {
    claude: [{ id: 'c1', is_default: false }, { id: 'c2', is_default: true }],
    codex: [{ id: 'x1', is_default: false }],
  }
  assert.deepEqual(setupTargetFor('claude', models, accounts), { engine: 'claude', model: 'claude-sonnet-4-6', accountId: 'c2' })
  // No default Codex account: the shared login, and the engine's own model.
  assert.deepEqual(setupTargetFor('codex', models, accounts), { engine: 'codex', model: '', accountId: '' })
})

test('groupMcpRows: servers an agent proposed are left to Suggestions until reviewed', () => {
  const proposed = { ...fs, id: 'p1', name: 'proposed-fs', enabled: false, proposed: true }
  const rows = [
    serverRow(fs),
    builtinRow({ name: 'puppeteer', tools: 'mcp__puppeteer__*', tone: 'success' }, ''),
    serverRow(proposed),
  ]
  assert.deepEqual(
    groupMcpRows(rows, labels).map((g) => [g.key, g.label, g.rows.map((r) => r.id)]),
    [
      [GROUP_BUILTIN, 'Built-in', ['builtin:puppeteer']],
      ['stdio', 'STDIO', ['a1']],
    ],
  )
  // Reviewed (saved in the app): back in its transport folder.
  assert.deepEqual(groupMcpRows([serverRow({ ...proposed, proposed: false })], labels).map((g) => g.key), ['stdio'])
})

test('formFromServer: a proposal has key names but nothing stored yet', () => {
  const form = formFromServer({ ...fs, env_keys: ['FS_TOKEN'], header_keys: [], proposed: true })
  assert.deepEqual(form.envRows, [{ key: 'FS_TOKEN', value: '', existing: false }])
})
