// Unit tests for lib/mcpSuggestions.ts (the Managed / Suggestions tabs of Settings › MCP).
// Run: node --test src/lib/__tests__/mcpSuggestions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  FOUND_PREFIX,
  GROUP_AGENT,
  GROUP_LIBRARY,
  GROUP_MACHINE,
  GROUP_PROJECT_PREFIX,
  changedCopies,
  findFoundRow,
  goneCopies,
  foundIdOf,
  foundRows,
  groupSuggestions,
  rowTab,
  selectionQuery,
  suggestionCount,
  tabFromQuery,
} from '../mcpSuggestions.ts'
import { MCP_CATALOG, builtinRow, catalogRow, groupMcpRows, serverRow } from '../mcpRows.ts'

function found(over = {}) {
  return {
    id: 'S2|/h/.claude.json|pw',
    source: 'S2',
    scope: 'global',
    originLabel: '~/.claude.json',
    profile: null,
    projectId: null,
    app: null,
    name: 'playwright',
    importName: 'playwright',
    transport: 'stdio',
    summary: { transport: 'stdio', command: 'npx', args: ['-y', '@playwright/mcp'], url: null, env_keys: [], header_keys: [] },
    engineStatus: null,
    importable: true,
    state: 'not_managed',
    serverId: null,
    problem: null,
    conflicts: [],
    loadedInRuns: false,
    ...over,
  }
}

const server = { id: 's1', name: 'fs', description: '', transport: 'stdio', command: 'npx', args: [], url: null, enabled: true }
const proposed = { ...server, id: 'p1', name: 'proposed', enabled: false, proposed: true }
const labels = { machine: 'Found', project: (id) => `In ${id === 'p2' ? 'alpha' : 'zeta'}`, agent: 'Agent', library: 'Library' }

test('rowTab: built-ins and reviewed servers are managed; proposals, catalog and found rows are suggestions', () => {
  const rows = [
    builtinRow({ name: 'puppeteer', tools: 'mcp__puppeteer__*', tone: 'success' }, ''),
    serverRow(server),
    serverRow(proposed),
    catalogRow(MCP_CATALOG[0]),
    ...foundRows([found()], 'Global'),
  ]
  assert.deepEqual(rows.map(rowTab), ['managed', 'managed', 'suggested', 'suggested', 'suggested'])
})

test('foundRows: managed and changed rows stay out (they sit in Managed); the others keep a prefixed id', () => {
  const rows = foundRows(
    [
      found(),
      found({ id: 'S2|x|m', name: 'm', state: 'managed', serverId: 's9' }),
      found({ id: 'S6|x|corp', name: 'corp', state: 'blocked', importable: false }),
      found({ id: 'S2|x|bad', name: 'bad', state: 'unreadable', summary: null, problem: 'oops' }),
      found({ id: 'S2|x|ch', name: 'ch', state: 'changed', serverId: 's8' }),
    ],
    'Global',
  )
  assert.deepEqual(rows.map((r) => r.name), ['playwright', 'corp', 'bad'])
  assert.equal(rows[0].id, `${FOUND_PREFIX}S2|/h/.claude.json|pw`)
  assert.equal(rows[0].kind, 'found')
  assert.equal(rows[0].line, 'npx -y @playwright/mcp')
  assert.equal(rows[2].line, '~/.claude.json', 'no summary: its file')
  assert.equal(foundIdOf(rows[0].id), 'S2|/h/.claude.json|pw')
  assert.equal(foundIdOf('builtin:puppeteer'), null)
  assert.equal(foundIdOf(null), null)
})

test('foundRows: a connector names its profile, an http row shows its URL', () => {
  const rows = foundRows(
    [
      found({ id: 'S1|global|claude.ai Slack', source: 'S1', originLabel: 'claude.ai', name: 'claude.ai Slack', transport: 'connector', summary: null, profile: { ref: 'global', engine: 'claude', label: null } }),
      found({ id: 'S1|a|claude.ai Slack', source: 'S1', originLabel: 'claude.ai', name: 'claude.ai Slack', transport: 'connector', summary: null, profile: { ref: 'a', engine: 'claude', label: 'Work' } }),
      found({ id: 'S2|x|h', name: 'h', transport: 'http', summary: { transport: 'http', command: null, args: [], url: 'https://h', env_keys: [], header_keys: ['Authorization'] } }),
    ],
    'Global',
  )
  assert.deepEqual(rows.map((r) => [r.line, r.transport]), [
    ['claude.ai · Global', 'claudeai'],
    ['claude.ai · Work', 'claudeai'],
    ['https://h', 'http'],
  ])
})

test('groupSuggestions: found, then agent proposals, then the library; empty folders dropped', () => {
  const rows = [catalogRow(MCP_CATALOG[0]), serverRow(proposed), serverRow(server), ...foundRows([found()], 'Global')]
  assert.deepEqual(
    groupSuggestions(rows, labels).map((g) => [g.key, g.label, g.rows.map((r) => r.id)]),
    [
      [GROUP_MACHINE, 'Found', [`${FOUND_PREFIX}S2|/h/.claude.json|pw`]],
      [GROUP_AGENT, 'Agent', ['p1']],
      [GROUP_LIBRARY, 'Library', [`catalog:${MCP_CATALOG[0].name}`]],
    ],
  )
  // No found rows at all: only the agent and library folders.
  assert.deepEqual(groupSuggestions([serverRow(proposed), catalogRow(MCP_CATALOG[0])], labels).map((g) => g.key), [GROUP_AGENT, GROUP_LIBRARY])
  // The Managed tab never shows a proposal or a catalog entry.
  assert.deepEqual(groupMcpRows(rows, { builtin: 'B', transport: (t) => t }).map((g) => [g.key, g.rows.map((r) => r.id)]), [['stdio', ['s1']]])
})

test("groupSuggestions: a project's own servers get a folder per project, A–Z by name, after the global ones", () => {
  const rows = foundRows(
    [
      found({ id: 'S4|/z/.mcp.json|y', name: 'y', scope: 'project', projectId: 'p1', originLabel: '/z/.mcp.json' }),
      found(),
      found({ id: 'S3|/a|loc', source: 'S3', name: 'loc', scope: 'project', projectId: 'p2' }),
      found({ id: 'S4|/a/.mcp.json|m', name: 'm', scope: 'project', projectId: 'p2', state: 'managed', serverId: 's9' }),
    ],
    'Global',
  )
  assert.deepEqual(rows.map((r) => r.project ?? null), ['p1', null, 'p2'])
  assert.deepEqual(
    groupSuggestions(rows, labels).map((g) => [g.key, g.label, g.rows.map((r) => r.name)]),
    [
      [GROUP_MACHINE, 'Found', ['playwright']],
      [`${GROUP_PROJECT_PREFIX}p2`, 'In alpha', ['loc']],
      [`${GROUP_PROJECT_PREFIX}p1`, 'In zeta', ['y']],
    ],
  )
  // A project's importable rows count on the tab like the global ones.
  assert.equal(suggestionCount([found(), found({ scope: 'project', projectId: 'p1' })], []), 2)
})

test('suggestionCount: importable found rows plus proposals; managed, blocked and changed rows do not count', () => {
  const rows = [
    found(),
    found({ state: 'managed', serverId: 's9' }),
    found({ state: 'blocked', importable: false }),
    found({ state: 'not_managed', importable: false }),
    found({ state: 'changed', serverId: 's8' }),
    found({ state: 'unreadable' }),
  ]
  assert.equal(suggestionCount(rows, [server, proposed]), 2)
  // No found rows: only the proposal counts.
  assert.equal(suggestionCount([], [server, proposed]), 1)
  assert.equal(suggestionCount([], []), 0)
})

test('tabFromQuery / selectionQuery: the tab rides in the URL, Managed being the default', () => {
  assert.equal(tabFromQuery('suggested'), 'suggested')
  assert.equal(tabFromQuery('managed'), 'managed')
  assert.equal(tabFromQuery(undefined), null)
  assert.equal(tabFromQuery(['suggested']), null)
  assert.deepEqual(selectionQuery({ tab: 'suggested', id: null, isNew: false }), { tab: 'suggested' })
  assert.deepEqual(selectionQuery({ tab: 'suggested', id: 'found:S2|a|b', isNew: false }), { tab: 'suggested', id: 'found:S2|a|b' })
  assert.deepEqual(selectionQuery({ tab: 'managed', id: 's1', isNew: false }), { id: 's1' })
  assert.deepEqual(selectionQuery({ tab: 'managed', id: null, isNew: false }), {})
  assert.deepEqual(selectionQuery({ tab: 'suggested', id: null, isNew: true }), { new: '1' })
})

test('findFoundRow: a link by server name lands on its not-managed row, an importable one first', () => {
  const rows = [
    found({ id: 'S2|a|pw', state: 'managed', serverId: 's1' }),
    found({ id: 'S6|b|pw', state: 'blocked', importable: false }),
    found({ id: 'S4|c|pw', scope: 'project', projectId: 'p1' }),
    found({ id: 'S2|a|other', name: 'other' }),
  ]
  assert.equal(findFoundRow(rows, 'playwright')?.id, 'S4|c|pw')
  assert.equal(findFoundRow(rows.slice(0, 2), 'playwright')?.id, 'S6|b|pw')
  assert.equal(findFoundRow(rows.slice(0, 1), 'playwright'), null)
  assert.equal(findFoundRow(rows, 'missing'), null)
})

test('changedCopies: a managed copy whose source changed maps to its source row, by server id', () => {
  const rows = [
    found({ id: 'S2|a|x', state: 'changed', serverId: 's1' }),
    found({ id: 'S2|a|y', state: 'managed', serverId: 's2' }),
    found({ id: 'S2|a|z', state: 'changed', serverId: null }),
    found({ id: 'S4|p|x', state: 'changed', serverId: 's1', scope: 'project', projectId: 'p1' }),
  ]
  const copies = changedCopies(rows)
  assert.deepEqual([...copies.keys()], ['s1'])
  assert.equal(copies.get('s1')?.id, 'S2|a|x', 'the first row wins')
  assert.equal(changedCopies([]).size, 0)
})

test('goneCopies: managed copies whose source file is gone, by server id', () => {
  const view = { gone: [{ serverId: 's1', name: 'jira', originLabel: '~/.mcp.json' }, { serverId: 's2', name: 'pw', originLabel: '/x/.mcp.json' }] }
  const gone = goneCopies(view)
  assert.deepEqual([...gone.keys()], ['s1', 's2'])
  assert.equal(gone.get('s1')?.originLabel, '~/.mcp.json')
  assert.equal(goneCopies(null).size, 0, 'no view yet')
  assert.equal(goneCopies({}).size, 0, 'an older backend sent no list')
})
