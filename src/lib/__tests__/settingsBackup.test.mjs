// Unit tests for lib/settingsBackup.ts: the opt-in features of the backup import dialog, the accounts to sign in
// and the per-item preview (grouping, ticks, skip list).
// Run: node --test src/lib/__tests__/settingsBackup.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  BACKUP_SECTION_KEYS, COLLAPSE_OVER, defaultTicks, featureLabelKey, featureRiskKey, groupItems, isSelectable, itemStateKey, runsCommands,
  signInKindKey, skipList, startsCollapsed, summaryCounts, tickedFeatureIds,
} from '../settingsBackup.ts'

const offered = ['library.skills_global', 'orchestration.schedules', 'orchestration.dev_servers']

test('only ticked ids the backup offered are sent, in offered order', () => {
  const checked = { 'orchestration.dev_servers': true, 'orchestration.schedules': true, 'library.skills_global': false, 'x.unknown': true }
  assert.deepEqual(tickedFeatureIds(offered, checked), ['orchestration.schedules', 'orchestration.dev_servers'])
})

test('nothing ticked sends an empty list', () => {
  assert.deepEqual(tickedFeatureIds(offered, {}), [])
  assert.deepEqual(tickedFeatureIds([], { 'orchestration.schedules': true }), [])
})

test('labels reuse the Features page names, risks live under importConsent', () => {
  assert.equal(featureLabelKey('orchestration.schedules'), 'features.prop.orchestration.schedules')
  assert.equal(featureRiskKey('orchestration.schedules'), 'features.importConsent.risk.orchestration.schedules')
})

test('each account kind to sign in reuses its Accounts / Connections type name', () => {
  assert.equal(signInKindKey('claude'), 'settings.accounts.typeClaude')
  assert.equal(signInKindKey('codex'), 'settings.accounts.typeCodex')
  assert.equal(signInKindKey('azure'), 'settings.connections.types.azure')
})

// ---- Per-item import preview ----

const item = (section, label, state, extra = {}) =>
  ({ section, key: `${section}:${label}`, label, state, hasSecret: false, foreignPath: false, ...extra })

const items = [
  item('projects', '/Users/b/app', 'new', { foreignPath: true }),
  item('codexAccounts', 'Codex Work', 'new'),
  item('skills', 'Writer', 'overwrite'),
  item('claudeAccounts', 'Claude Work', 'identical'),
  item('skills', 'Reader', 'identical'),
  item('notes', 'n1', 'keepLocal'),
  item('future', 'x', 'new'),
  item('githubAccounts', 'gh', 'overwrite', { hasSecret: true }),
]

test('groupItems orders sections like the counts grid and counts states', () => {
  const groups = groupItems(items)
  assert.deepEqual(groups.map((g) => g.section),
    ['skills', 'githubAccounts', 'claudeAccounts', 'codexAccounts', 'notes', 'projects', 'future'])
  assert.deepEqual(groups[0].items.map((i) => i.label), ['Writer', 'Reader'])
  assert.deepEqual(groups[0].counts, { new: 0, overwrite: 1, identical: 1, keepLocal: 0 })
  assert.deepEqual(summaryCounts(items), { new: 3, overwrite: 2, identical: 2, keepLocal: 1 })
})

test('identical and keepLocal are never selectable nor in the skip list', () => {
  assert.equal(isSelectable('new'), true)
  assert.equal(isSelectable('overwrite'), true)
  assert.equal(isSelectable('identical'), false)
  assert.equal(isSelectable('keepLocal'), false)
  const ticks = Object.fromEntries(items.map((i) => [i.key, false]))
  assert.deepEqual(skipList(items, ticks),
    ['projects:/Users/b/app', 'codexAccounts:Codex Work', 'skills:Writer', 'future:x', 'githubAccounts:gh'])
})

test('default ticks select every new and overwrite item', () => {
  assert.deepEqual(Object.keys(defaultTicks(items)).sort(),
    ['codexAccounts:Codex Work', 'future:x', 'githubAccounts:gh', 'projects:/Users/b/app', 'skills:Writer'])
  assert.ok(Object.values(defaultTicks(items)).every((v) => v === true))
  assert.deepEqual(skipList(items, defaultTicks(items)), [])
})

test('skip list holds only unticked selectable keys in item order', () => {
  const ticks = { ...defaultTicks(items), 'githubAccounts:gh': false, 'codexAccounts:Codex Work': false }
  assert.deepEqual(skipList(items, ticks), ['codexAccounts:Codex Work', 'githubAccounts:gh'])
  // A duplicated entry (hand-edited file) is named once.
  const twice = [...items, item('githubAccounts', 'gh', 'new')]
  assert.deepEqual(skipList(twice, ticks), ['codexAccounts:Codex Work', 'githubAccounts:gh'])
  // No tick entry yet counts as ticked, like the checkbox shows it.
  assert.deepEqual(skipList([item('skills', 'New', 'new')], {}), [])
})

test('a section over 20 items starts collapsed, unless its entries run commands', () => {
  const many = (n, section = 'skills') => Array.from({ length: n }, (_, i) => item(section, `s${i}`, 'new'))
  assert.equal(COLLAPSE_OVER, 20)
  assert.equal(startsCollapsed(groupItems(many(20))[0]), false)
  assert.equal(startsCollapsed(groupItems(many(21))[0]), true)
  // What runs on this computer stays in view, however many there are.
  assert.equal(startsCollapsed(groupItems(many(21, 'mcpServers'))[0]), false)
  assert.equal(startsCollapsed(groupItems(many(21, 'worktreeScripts'))[0]), false)
})

test('no items (older backend or itemsError) gives an empty skip list', () => {
  assert.deepEqual(groupItems([]), [])
  assert.deepEqual(skipList([], {}), [])
  assert.deepEqual(defaultTicks([]), {})
})

// ---- Entries that run commands (MCP servers, worktree scripts) ----

test('worktree scripts are listed right after projects', () => {
  const groups = groupItems([item('future', 'x', 'new'), item('worktreeScripts', 'app · setup', 'new'), item('projects', 'app', 'new')])
  assert.deepEqual(groups.map((g) => g.section), ['projects', 'worktreeScripts', 'future'])
})

test('runsCommands holds while a selectable MCP server or worktree script is ticked', () => {
  const mcp = item('mcpServers', 'lint', 'new')
  const script = item('worktreeScripts', 'app · setup', 'new')
  const skill = item('skills', 'Writer', 'new')
  const all = [mcp, script, skill]
  assert.equal(runsCommands(all, defaultTicks(all)), true)
  assert.equal(runsCommands(all, { [mcp.key]: false }), true)
  assert.equal(runsCommands(all, { [mcp.key]: false, [script.key]: false }), false)
  // No tick entry counts as ticked, like the checkbox.
  assert.equal(runsCommands([script], {}), true)
  // An overwriting server is selectable too.
  assert.equal(runsCommands([item('mcpServers', 'fs', 'overwrite')], {}), true)
  // Rows without a checkbox never write anything.
  const kept = [item('worktreeScripts', 'app · setup', 'keepLocal'), item('mcpServers', 'fs', 'identical')]
  assert.equal(runsCommands(kept, {}), false)
  assert.equal(runsCommands([skill], {}), false)
})

test('a worktree script kept here says it keeps this computer\'s commands', () => {
  assert.equal(itemStateKey(item('worktreeScripts', 'app · setup', 'keepLocal')), 'backupImport.items.keepLocalCommands')
  assert.equal(itemStateKey(item('notes', 'n1', 'keepLocal')), 'backupImport.items.keepLocal')
  assert.equal(itemStateKey(item('worktreeScripts', 'app · setup', 'new')), 'backupImport.items.new')
})

test('the counts grid lists every section the import writes, each named in en and vi', () => {
  for (const key of ['responseStyles', 'archivedSessions', 'bookmarks', 'worktreeScripts']) {
    assert.ok(BACKUP_SECTION_KEYS.includes(key), key)
  }
  for (const lang of ['en', 'vi']) {
    const { backup } = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/settings.json`, import.meta.url), 'utf8'))
    for (const key of BACKUP_SECTION_KEYS) assert.equal(typeof backup.sections[key], 'string', `${lang}: ${key}`)
  }
})

test('every section Bundle::info counts has a key here', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/commands/settings_backup.rs', import.meta.url), 'utf8')
  const start = rust.indexOf('fn info(&self)')
  const body = rust.slice(start, rust.indexOf('.into_iter()', start))
  const keys = [...body.matchAll(/\("([A-Za-z]+)", self\./g)].map((m) => m[1])
  // A changed Rust shape must fail here, not pass on an empty list.
  assert.ok(start >= 0 && keys.length >= 20, `found ${keys.length} keys`)
  for (const key of keys) assert.ok(BACKUP_SECTION_KEYS.includes(key), key)
  // `secretNotes` is counted only at import, from the sealed part.
  assert.deepEqual(BACKUP_SECTION_KEYS.filter((key) => !keys.includes(key)), ['secretNotes'])
})

test('backup password length: both settings cards use the backend minimum', () => {
  const rust = readFileSync(new URL('../../../src-tauri/src/commands/settings_backup.rs', import.meta.url), 'utf8')
  const found = [...rust.matchAll(/\bconst\s+MIN_PASSWORD_LEN\s*:\s*usize\s*=\s*(\d+)\s*;/g)]
  assert.equal(found.length, 1, 'MIN_PASSWORD_LEN must be declared once in settings_backup.rs')
  // The cards keep their own copy (not exported), so read it from the component source.
  for (const card of ['../../components/SettingsBackup.vue', '../../components/settings/AutoBackupSettings.vue']) {
    const fe = [...readFileSync(new URL(card, import.meta.url), 'utf8').matchAll(/\bconst\s+MIN_PASSWORD\s*=\s*(\d+)\b/g)]
    assert.equal(fe.length, 1, `MIN_PASSWORD must be declared once in ${card}`)
    assert.equal(Number(fe[0][1]), Number(found[0][1]), card)
  }
})

test('the export password is counted in characters like the backend, not UTF-16 units', () => {
  // passwordError counts code points (4 emoji = 4 characters, see autoBackup.test.mjs); the card must go through it.
  const card = readFileSync(new URL('../../components/SettingsBackup.vue', import.meta.url), 'utf8')
  assert.match(card, /import \{ passwordError \} from '@\/lib\/autoBackup'/)
  assert.match(card, /passwordError\(exportPassword\.value, exportPasswordConfirm\.value, MIN_PASSWORD\)/)
  assert.doesNotMatch(card, /exportPassword\.value\.length/)
})
