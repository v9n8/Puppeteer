// Unit tests for lib/cliSlashHidden.ts (which Claude CLI built-ins the `/` palette hides,
// and that Codex lists pass through untouched).
// Run: node --test src/lib/__tests__/cliSlashHidden.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { HIDDEN_CLAUDE_SLASH, visibleSlashCommands } from '../cliSlashHidden.ts'
import { mergeDiskSlashNames, slashScopeIndex } from '../slashScopes.ts'

const item = (scope, kind, engine, name, description = '') => ({
  kind, engine, scope, name, description, path: '', entry: '', mtime: null, hash: null, status: 'file', link_target: null, error: null,
})
const g = (kind, engine, name) => item('global', kind, engine, name)
const p = (kind, engine, name) => item('project', kind, engine, name)
const noDisk = new Set()

const DENYLIST = [
  'color', 'focus', 'agents', 'config', 'output-style', 'rename', 'mcp', 'heapdump', 'fast',
  'autocompact', 'auto-mode-setup', 'import', 'usage-credits', 'extra-usage', 'design-consent',
  'design-revoke', 'workflow-launch-exec',
]

test('the denylist holds exactly the 17 probed names', () => {
  assert.equal(HIDDEN_CLAUDE_SLASH.size, 17)
  assert.deepEqual([...HIDDEN_CLAUDE_SLASH].sort(), [...DENYLIST].sort())
})

test('claude: every denylisted name is dropped', () => {
  assert.deepEqual(visibleSlashCommands([...DENYLIST, 'compact'], 'claude', noDisk), ['compact'])
})

test('claude: names starting with __ are dropped, mcp__ prompts are not', () => {
  assert.deepEqual(visibleSlashCommands(['__remote-workflow', '__anything', 'mcp__x__y'], 'claude', noDisk), ['mcp__x__y'])
})

test('claude: Keep built-ins stay', () => {
  const keep = ['compact', 'clear', 'context', 'usage', 'init', 'security-review', 'goal', 'recap']
  assert.deepEqual(visibleSlashCommands(keep, 'claude', noDisk), keep)
})

test('claude: model and effort stay (Puppeteer opens its own menu for them)', () => {
  assert.deepEqual(visibleSlashCommands(['model', 'effort'], 'claude', noDisk), ['model', 'effort'])
})

test('claude: bundled skills, plugin entries and MCP prompts stay', () => {
  const names = ['workflow-authoring', 'code-review', 'evon:ui-ux', 'mcp__x__y']
  assert.deepEqual(visibleSlashCommands(names, 'claude', noDisk), names)
})

test("claude: the user's own skill or command with a hidden name stays", () => {
  assert.deepEqual(visibleSlashCommands(['config', 'color'], 'claude', new Set(['config'])), ['config'])
  assert.deepEqual(visibleSlashCommands(['__mine', '__other'], 'claude', new Set(['__mine'])), ['__mine'])
})

test('claude: a new session list (cache + disk merge) is filtered against the real disk index', () => {
  const global = [g('skill', 'claude', 'config')]
  const project = [p('command', 'claude', 'color')]
  const merged = mergeDiskSlashNames(['compact', 'color', 'heapdump'], global, project, 'claude')
  const index = slashScopeIndex(global, project, 'claude')
  assert.deepEqual(visibleSlashCommands(merged, 'claude', index), ['compact', 'color', 'config'])
})

test('claude: a name not in the denylist stays (a future CLI command shows)', () => {
  assert.deepEqual(visibleSlashCommands(['brand-new-command'], 'claude', noDisk), ['brand-new-command'])
})

test('claude: kept names keep their order', () => {
  assert.deepEqual(
    visibleSlashCommands(['a', 'color', 'b', 'heapdump', 'c', '__x', 'd'], 'claude', noDisk),
    ['a', 'b', 'c', 'd'],
  )
})

test('codex: the list passes item for item, even with hidden Claude names', () => {
  const names = ['compact', 'review', 'color', 'config', 'x:y', '__z']
  const out = visibleSlashCommands(names, 'codex', noDisk)
  assert.deepEqual(out, names)
  assert.notEqual(out, names)
})

test('no engine picked: the list is not filtered', () => {
  assert.deepEqual(visibleSlashCommands(['compact', 'color'], '', noDisk), ['compact', 'color'])
})

test('empty list gives an empty list', () => {
  assert.deepEqual(visibleSlashCommands([], 'claude', noDisk), [])
})
