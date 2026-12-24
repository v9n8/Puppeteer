// Unit tests for lib/libraryDisk.ts (Library screen, UX-54).
// Run: node --test src/lib/__tests__/libraryDisk.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  createTargets, validItemName, DISK_ITEM_KINDS, deletesLink, isLibraryConflict, isLibraryExists, kindGroups, libraryPlace, libraryQuery,
  locationArgs, materializeCounts, materializePaths, memoryItem, memoryKindFor, memoryKindOf, pathEngine, rescansAfterSave, tomlFence, validNewName,
} from '../libraryDisk.ts'
import { readFileSync } from 'node:fs'

const item = (kind, name, engine = 'claude', description = '') => ({
  kind, name, engine, description, path: `/h/${engine}/${kind}/${name}`, status: 'file',
})

const items = [
  item('skill', 'pr-review', 'codex'),
  item('skill', 'pr-review', 'claude', 'Review a PR'),
  item('skill', 'deploy'),
  item('agent', 'tester', 'claude', 'Writes tests'),
]

test('kindGroups: the four kinds in order, empty ones kept, rows by name then engine', () => {
  const groups = kindGroups(items, '', (k) => k.toUpperCase())
  assert.deepEqual(groups.map((g) => [g.key, g.label, g.rows.length]), [
    ['skill', 'SKILL', 3], ['rule', 'RULE', 0], ['command', 'COMMAND', 0], ['agent', 'AGENT', 1],
  ])
  assert.deepEqual(groups[0].rows.map((r) => `${r.item.name}/${r.item.engine}`), [
    'deploy/claude', 'pr-review/claude', 'pr-review/codex',
  ])
  assert.equal(groups[0].rows[0].id, '/h/claude/skill/deploy')
})

test('kindGroups: a search keeps only the groups with a match, on name or description', () => {
  assert.deepEqual(kindGroups(items, 'TESTS', String).map((g) => [g.key, g.rows.length]), [['agent', 1]])
  assert.deepEqual(kindGroups(items, 'review', String).map((g) => [g.key, g.rows.length]), [['skill', 2]])
  assert.deepEqual(kindGroups(items, 'nothing', String), [])
})

test('kindGroups: a project\'s tab adds Memory after the four', () => {
  const memory = memoryItem('project_claude', '/p', { path: '/p/CLAUDE.md', link_target: null, exists: true, content: '', size: 0, hash: 'h', managed_blocks: [] })
  const groups = kindGroups([...items, memory], '', String, [...DISK_ITEM_KINDS, 'memory'])
  assert.deepEqual(groups.map((g) => [g.key, g.rows.length]), [
    ['skill', 3], ['rule', 0], ['command', 0], ['agent', 1], ['memory', 1],
  ])
  // Global keeps the four: a memory row isn't listed there.
  assert.deepEqual(kindGroups(items, '', String).map((g) => g.key), ['skill', 'rule', 'command', 'agent'])
})

test('memoryItem: a row per project file, there or not, or failing to read', () => {
  const file = (over) => ({ path: '/p/AGENTS.md', link_target: null, exists: true, content: 'x', size: 1, hash: 'h1', managed_blocks: [], ...over })

  const agents = memoryItem('project_agents', '/p', file({}))
  assert.equal(agents.kind, 'memory')
  assert.deepEqual([agents.engine, agents.name, agents.path, agents.hash, agents.status, agents.missing, agents.error], [
    'codex', 'AGENTS.md', '/p/AGENTS.md', 'h1', 'file', false, null,
  ])
  assert.equal(memoryKindOf(agents), 'project_agents')

  const missing = memoryItem('project_claude', '/p', file({ path: '/p/CLAUDE.md', exists: false, hash: null, content: '' }))
  assert.deepEqual([missing.engine, missing.name, missing.hash, missing.missing], ['claude', 'CLAUDE.md', null, true])
  assert.equal(memoryKindOf(missing), 'project_claude')

  const linked = memoryItem('project_agents', '/p', file({ link_target: '/p/CLAUDE.md' }))
  assert.deepEqual([linked.status, linked.link_target], ['symlink', '/p/CLAUDE.md'])

  // A failed read keeps its row, at the path the file would have.
  const failed = memoryItem('project_claude', '/p/', 'links outside the project')
  assert.deepEqual([failed.path, failed.error, failed.missing, failed.hash], [
    '/p/CLAUDE.md', 'links outside the project', false, null,
  ])
})

test('rescansAfterSave: only a Claude agent, whose model-off flag comes from the scan', () => {
  assert.equal(rescansAfterSave({ kind: 'agent', engine: 'claude' }), true)
  assert.equal(rescansAfterSave({ kind: 'agent', engine: 'codex' }), false)
  assert.equal(rescansAfterSave({ kind: 'command', engine: 'claude' }), false)
  assert.equal(rescansAfterSave({ kind: 'memory', engine: 'claude' }), false)
  // The Library view wires it into its save handler (no component-mount tests in the repo).
  const view = readFileSync(new URL('../../views/LibraryView.vue', import.meta.url), 'utf8')
  const onSaved = view.match(/function onSaved\([^)]*\) \{([\s\S]*?)\n\}/)
  assert.ok(onSaved, 'onSaved not found in LibraryView.vue')
  assert.match(onSaved[1], /if \(rescansAfterSave\(it\)\) void scan\(\)/)
})

test('deletesLink: links are removed, files go to the trash', () => {
  assert.equal(deletesLink({ status: 'puppeteer_link' }), true)
  assert.equal(deletesLink({ status: 'symlink' }), true)
  assert.equal(deletesLink({ status: 'file' }), false)
  assert.equal(deletesLink({ status: 'git_tracked' }), false)
})

test('error prefixes from the backend', () => {
  assert.equal(isLibraryConflict('library_conflict: /a changed on disk'), true)
  assert.equal(isLibraryConflict('library_exists: /a already exists'), false)
  assert.equal(isLibraryExists('library_exists: /a already exists'), true)
  assert.equal(isLibraryExists(new Error('boom')), false)
})

test('libraryPlace / libraryQuery: the URL query round-trips', () => {
  assert.deepEqual(libraryPlace({}), { scope: 'global', projectId: null, engine: 'claude', path: null })
  assert.deepEqual(libraryPlace({ scope: 'project', project: 'p1', path: '/x/SKILL.md' }), {
    scope: 'project', projectId: 'p1', engine: 'claude', path: '/x/SKILL.md',
  })
  // A project link opens its tab without `scope`; Global drops the project.
  assert.deepEqual(libraryPlace({ project: 'p1' }), { scope: 'project', projectId: 'p1', engine: 'claude', path: null })
  assert.deepEqual(libraryPlace({ scope: 'global', project: 'p1' }), { scope: 'global', projectId: null, engine: 'claude', path: null })
  assert.deepEqual(libraryPlace({ scope: 'project', project: ['a'], path: '' }), { scope: 'project', projectId: null, engine: 'claude', path: null })
  // A scope-only link opens Claude's library; an explicit engine is kept.
  assert.equal(libraryPlace({ scope: 'global', engine: 'codex' }).engine, 'codex')
  assert.equal(libraryPlace({ scope: 'global', engine: 'gemini' }).engine, 'claude')

  const place = { scope: 'project', projectId: 'p1', engine: 'claude', path: '/x/a.md' }
  assert.deepEqual(libraryQuery(place), { scope: 'project', project: 'p1', engine: 'claude', path: '/x/a.md' })
  assert.deepEqual(libraryPlace(libraryQuery(place)), place)
  assert.deepEqual(libraryQuery({ scope: 'global', projectId: 'p1', engine: 'codex', path: null }), { scope: 'global', engine: 'codex' })
})

test('libraryPlace: an item path of another project or engine than the link selects is dropped', () => {
  const projects = [{ id: 'p1', path: '/p1' }, { id: 'p2', path: '/p2' }, { id: 'p2a', path: '/p2/apps/a' }]
  assert.equal(libraryPlace({ scope: 'project', project: 'p1', engine: 'claude', path: '/p2/.claude/rules/x.md' }, projects).path, null)
  assert.equal(libraryPlace({ scope: 'project', project: 'p1', engine: 'codex', path: '/p1/.claude/rules/x.md' }, projects).path, null)
  // The deepest registered project owns a nested path.
  assert.deepEqual(libraryPlace({ path: '/p2/apps/a/.claude/agents/x.md' }, projects), {
    scope: 'project', projectId: 'p2a', engine: 'claude', path: '/p2/apps/a/.claude/agents/x.md',
  })
  // Config rows: a Codex one by its id, an old one is Claude's.
  assert.equal(libraryPlace({ scope: 'global', path: 'codex-toml:plugin:user:x@m' }).engine, 'codex')
  assert.equal(libraryPlace({ scope: 'global', path: 'hook:user:Stop:abc:1' }).engine, 'claude')
  assert.equal(pathEngine('C:\\p\\.agents\\skills\\x\\SKILL.md'), 'codex')
})

test('locationArgs: a project only with the project scope', () => {
  assert.deepEqual(locationArgs({ scope: 'global', engine: 'codex', projectId: 'p1' }), { scope: 'global', engine: 'codex', projectId: null })
  assert.deepEqual(locationArgs({ scope: 'project', engine: 'claude', projectId: 'p1' }), { scope: 'project', engine: 'claude', projectId: 'p1' })
  assert.deepEqual(['user', 'codex_user', 'project_claude', 'project_agents'].map((k) => memoryKindOf(memoryItem(k, '/p', 'x'))), [
    'user', 'codex_user', 'project_claude', 'project_agents',
  ])
  assert.equal(memoryKindFor('codex', 'project'), 'project_agents')
  const alias = memoryItem('project_claude', '/p', { path: '/p/CLAUDE.md', link_target: '/p/AGENTS.md', exists: true, content: '', size: 0, hash: 'h', managed_blocks: [], alias_of: '/p/AGENTS.md' })
  assert.deepEqual([alias.alias_of, alias.shared_with, alias.status], ['/p/AGENTS.md', null, 'symlink'])
})

const link = (entry, extra = {}) => ({
  kind: 'skill', engine: 'claude', name: entry, entry, target: `/lib/${entry}`, git_tracked: false, error: null, ...extra,
})
const plan = [
  { scope: 'global', project_id: null, project_name: null, root: '/h', links: [link('/h/a')], agents_md: null },
  {
    scope: 'project', project_id: 'p1', project_name: 'P', root: '/p',
    links: [link('/p/b', { git_tracked: true }), link('/p/gone', { error: 'target missing' })],
    agents_md: { path: '/p/AGENTS.md', blocks: ['rule:x'], git_tracked: true, error: null },
  },
  {
    scope: 'project', project_id: 'p2', project_name: 'Q', root: '/q', links: [],
    agents_md: { path: '/q/AGENTS.md', blocks: ['rule:y'], git_tracked: false, error: 'is a link' },
  },
]

test('materializePaths: every link and AGENTS.md that can change, in order; blocked ones left out', () => {
  assert.deepEqual(materializePaths(plan), ['/h/a', '/p/b', '/p/AGENTS.md'])
  assert.deepEqual(materializePaths([]), [])
})

test('materializeCounts: what changes and how much of it git tracks, blocked ones left out', () => {
  assert.deepEqual(materializeCounts(plan), { changes: 3, inGit: 2 })
})

test('Only offer this engine’s supported files in each library', () => {
  assert.deepEqual(createTargets('codex'), ['skill', 'command', 'agent'])
  assert.deepEqual(createTargets('claude'), ['skill', 'rule', 'command', 'agent'])
})

test('Legacy item links identify the owning engine and project, explicit scope wins', () => {
  const projects = [{ id: 'p2', path: '/p2' }]
  for (const path of ['/p2/.agents/skills/x/SKILL.md', '/p2/.codex/prompts/x.md', '/p2/.codex/agents/x.toml', '/p2/AGENTS.md']) {
    assert.deepEqual(libraryPlace({ path }, projects), { scope: 'project', projectId: 'p2', engine: 'codex', path })
  }
  assert.equal(libraryPlace({ path: '/custom/agents/x.toml' }).engine, 'codex')
  assert.equal(libraryPlace({ path: '/custom/prompts/x.md' }).engine, 'codex')
  assert.equal(libraryPlace({ scope: 'global', engine: 'claude', path: '/p2/AGENTS.md' }, projects).path, null)
  const place = { scope: 'project', engine: 'codex', projectId: 'p2', path: '/p2/AGENTS.md' }
  assert.deepEqual(libraryPlace(libraryQuery(place), projects), place)
  const row = memoryItem('codex_user', '', { path: '/custom/AGENTS.md', exists: true, hash: 'h' })
  assert.equal(row.scope, 'global')
  assert.equal(memoryKindOf(row), 'codex_user')
})

test('validItemName: one plain path part', () => {
  for (const ok of ['tmp-skill', 'a b', 'x.y']) assert.equal(validItemName(ok), true, ok)
  for (const bad of ['', '  ', '.hidden', 'a/b', 'a\\b', '..', 'a..b']) assert.equal(validItemName(bad), false, bad)
})

test('tomlFence: no line of the file can close the fence', () => {
  assert.equal(tomlFence('name = "a"'), '```toml\nname = "a"\n```')
  const tricky = 'developer_instructions = """\n````\n# not a heading\n````\n"""'
  const fenced = tomlFence(tricky)
  assert.ok(fenced.startsWith('`````toml\n') && fenced.endsWith('\n`````'))
  assert.equal(fenced.slice('`````toml\n'.length, -'\n`````'.length), tricky)
})

test('memoryItem: a link into another library is carried for the read-only label', () => {
  const row = memoryItem('user', '', { path: '/h/.claude/CLAUDE.md', link_target: '/h/dots/CLAUDE.md', exists: true, content: '', size: 0, hash: 'h', managed_blocks: [], linked_into: '/h/dots/CLAUDE.md' })
  assert.deepEqual([row.linked_into, row.alias_of], ['/h/dots/CLAUDE.md', null])
})

test('pathEngine: whole item shapes, Claude and Codex folders before a Codex home elsewhere', () => {
  // A Claude skill named `prompts`, Memory of a project folder named `prompts` / `agents`.
  assert.equal(pathEngine('/Users/a/.claude/skills/prompts/SKILL.md'), 'claude')
  assert.equal(pathEngine('/w/prompts/CLAUDE.md'), 'claude')
  assert.equal(pathEngine('/w/agents/.claude/agents/rev.md'), 'claude')
  assert.equal(pathEngine('/w/prompts/.agents/skills/x/SKILL.md'), 'codex')
  assert.equal(pathEngine('/w/prompts/SKILL.md'), null)
  assert.equal(pathEngine('/custom/prompts/plan.md'), 'codex')
  assert.equal(pathEngine('/custom/agents/rev.toml'), 'codex')
  const claudeSkill = '/Users/a/.claude/skills/prompts/SKILL.md'
  assert.equal(libraryPlace({ scope: 'global', engine: 'claude', path: claudeSkill }).path, claudeSkill)
  const projects = [{ id: 'p', path: '/w/prompts' }]
  assert.deepEqual(libraryPlace({ path: '/w/prompts/CLAUDE.md' }, projects), { scope: 'project', projectId: 'p', engine: 'claude', path: '/w/prompts/CLAUDE.md' })
})

test('libraryPlace: an old Windows item link finds its project', () => {
  const projects = [{ id: 'w', path: 'C:\\code\\app' }]
  const path = 'C:\\code\\app\\.codex\\prompts\\plan.md'
  assert.deepEqual(libraryPlace({ path }, projects), { scope: 'project', projectId: 'w', engine: 'codex', path })
})

test('validNewName: a Codex prompt needs a name `/` can call', () => {
  for (const ok of ['plan', 'v2.fix:all-now_x']) assert.equal(validNewName(ok, 'codex', 'command'), true, ok)
  for (const bad of ['my plan', 'kế-hoạch', '-x', '_x']) assert.equal(validNewName(bad, 'codex', 'command'), false, bad)
  assert.equal(validNewName('my plan', 'claude', 'command'), true)
  assert.equal(validNewName('my skill', 'codex', 'skill'), true)
  assert.equal(validNewName('a/b', 'claude', 'skill'), false)
})

test('an explicit Claude library can open a skill under CLAUDE_CONFIG_DIR', () => {
  const path = '/custom/claude-profile/skills/probe/SKILL.md'
  assert.equal(libraryPlace({ scope: 'global', engine: 'claude', path }).path, path)
  assert.equal(pathEngine('/custom/codex/AGENTS.override.md'), 'codex')
})
