// Unit tests for lib/slashScopes.ts (which `/` palette items are Global,
// project or plugin, from the `library_scan` results).
// Run: node --test src/lib/__tests__/slashScopes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { slashScopeIndex, slashBadge, slashNameTip, slashRows, mergeDiskSlashNames } from '../slashScopes.ts'

const item = (scope, kind, engine, name, description = '') => ({
  kind, engine, scope, name, description, path: '', entry: '', mtime: null, hash: null, status: 'file', link_target: null, error: null,
})
const g = (kind, engine, name, description) => item('global', kind, engine, name, description)
const p = (kind, engine, name, description) => item('project', kind, engine, name, description)
const empty = new Map()

test('only skills and commands are slash items; rules and agents are ignored', () => {
  const index = slashScopeIndex(
    [g('skill', 'claude', 'sk'), g('command', 'claude', 'cmd'), g('rule', 'claude', 'ru'), g('agent', 'claude', 'ag')],
    [p('rule', 'claude', 'pru'), p('agent', 'claude', 'pag')],
    'claude',
  )
  assert.deepEqual([...index.keys()].sort(), ['cmd', 'sk'])
})

test("the session's engine picks the items", () => {
  const global = [g('skill', 'claude', 'c-skill'), g('skill', 'codex', 'x-skill'), g('command', 'codex', 'x-prompt')]
  const project = [p('command', 'claude', 'c-cmd'), p('skill', 'codex', 'x-proj')]
  assert.deepEqual([...slashScopeIndex(global, project, 'claude').keys()].sort(), ['c-cmd', 'c-skill'])
  assert.deepEqual([...slashScopeIndex(global, project, 'codex').keys()].sort(), ['x-proj', 'x-prompt', 'x-skill'])
})

test('a global-only name is global', () => {
  const index = slashScopeIndex([g('skill', 'claude', 'g-ba', 'BA')], [], 'claude')
  assert.deepEqual(index.get('g-ba'), { scope: 'global', description: 'BA', alsoGlobal: false })
})

test('a project-only name is project', () => {
  const index = slashScopeIndex([], [p('command', 'claude', 'release', 'Cut')], 'claude')
  assert.deepEqual(index.get('release'), { scope: 'project', description: 'Cut', alsoGlobal: false })
})

test('the project copy wins over a global one with the same name', () => {
  const index = slashScopeIndex([g('skill', 'claude', 'ba', 'global one')], [p('skill', 'claude', 'ba', 'project one')], 'claude')
  assert.deepEqual(index.get('ba'), { scope: 'project', description: 'project one', alsoGlobal: true })
})

test('a project skill and command with the same name stay also-global', () => {
  const index = slashScopeIndex(
    [g('skill', 'claude', 'ba')],
    [p('skill', 'claude', 'ba', 'skill'), p('command', 'claude', 'ba', 'command')],
    'claude',
  )
  assert.deepEqual(index.get('ba'), { scope: 'project', description: 'command', alsoGlobal: true })
})

test('the description is kept verbatim; a missing one becomes empty', () => {
  const index = slashScopeIndex([g('skill', 'claude', 'a', 'Line 1 — ü'), g('skill', 'claude', 'b', undefined)], [], 'claude')
  assert.equal(index.get('a').description, 'Line 1 — ü')
  assert.equal(index.get('b').description, '')
})

test('no scans give an empty index', () => {
  assert.equal(slashScopeIndex([], [], 'claude').size, 0)
})

test('a global hit gets the global badge', () => {
  const index = slashScopeIndex([g('skill', 'claude', 'g-ba')], [], 'claude')
  assert.equal(slashBadge('g-ba', index), 'global')
})

test('a project hit gets no badge, also when it is also global', () => {
  const index = slashScopeIndex([g('skill', 'claude', 'ba')], [p('skill', 'claude', 'ba'), p('command', 'claude', 'release')], 'claude')
  assert.equal(slashBadge('ba', index), null)
  assert.equal(slashBadge('release', index), null)
})

test('an unscanned name with a colon is a plugin', () => {
  assert.equal(slashBadge('anthropic-skills:docx', empty), 'plugin')
})

test('a built-in gets no badge', () => {
  assert.equal(slashBadge('compact', empty), null)
})

test('a scanned name with a colon follows the index', () => {
  assert.equal(slashBadge('a:b', slashScopeIndex([g('command', 'claude', 'a:b')], [], 'claude')), 'global')
  assert.equal(slashBadge('a:b', slashScopeIndex([], [p('command', 'claude', 'a:b')], 'claude')), null)
})

test('the name tip shows the description, the also-global line, both, or nothing', () => {
  const entry = (description, alsoGlobal) => ({ scope: 'project', description, alsoGlobal })
  assert.equal(slashNameTip(entry('d', false), 'Also…'), 'd')
  assert.equal(slashNameTip(entry('', true), 'Also…'), 'Also…')
  assert.equal(slashNameTip(entry('d', true), 'Also…'), 'd\nAlso…')
  assert.equal(slashNameTip(entry('', false), 'Also…'), '')
  assert.equal(slashNameTip(undefined, 'Also…'), '')
})

test('rows keep the matched order and carry badge and tip', () => {
  const index = slashScopeIndex(
    [g('skill', 'claude', 'g-ba', 'Global BA'), g('skill', 'claude', 'ba', 'old')],
    [p('skill', 'claude', 'ba', 'Project BA')],
    'claude',
  )
  assert.deepEqual(slashRows(['g-ba', 'ba', 'x:y', 'compact'], index, 'Also'), [
    { name: 'g-ba', badge: 'global', tip: 'Global BA' },
    { name: 'ba', badge: null, tip: 'Project BA\nAlso' },
    { name: 'x:y', badge: 'plugin', tip: '' },
    { name: 'compact', badge: null, tip: '' },
  ])
})

test('merge: cached names first in order, disk extras after, sorted, no duplicate', () => {
  assert.deepEqual(
    mergeDiskSlashNames(['compact', 'g-unit-testing'], [g('skill', 'claude', 'g-us'), g('skill', 'claude', 'g-unit-testing')], [], 'claude'),
    ['compact', 'g-unit-testing', 'g-us'],
  )
  assert.deepEqual(
    mergeDiskSlashNames(['compact'], [g('skill', 'claude', 'z'), g('command', 'claude', 'a')], [p('skill', 'claude', 'm')], 'claude'),
    ['compact', 'a', 'm', 'z'],
  )
})

test('merge: project skills and commands join; agents and rules do not', () => {
  const names = mergeDiskSlashNames(
    [],
    [],
    [p('command', 'claude', 'us'), p('skill', 'claude', 'api'), p('agent', 'claude', 'reviewer'), p('rule', 'claude', 'style')],
    'claude',
  )
  assert.deepEqual(names, ['api', 'us'])
})

test("merge: only the session engine's items join", () => {
  const global = [g('skill', 'claude', 'c-skill'), g('skill', 'codex', 'x-skill')]
  const project = [p('command', 'claude', 'c-cmd'), p('command', 'codex', 'x-cmd')]
  assert.deepEqual(mergeDiskSlashNames([], global, project, 'claude'), ['c-cmd', 'c-skill'])
  assert.deepEqual(mergeDiskSlashNames([], global, project, 'codex'), ['x-cmd', 'x-skill'])
})

test('merge: a name in Global and project, or skill and command, is listed once', () => {
  const names = mergeDiskSlashNames(
    [],
    [g('skill', 'claude', 'ba')],
    [p('skill', 'claude', 'ba'), p('skill', 'claude', 'rel'), p('command', 'claude', 'rel')],
    'claude',
  )
  assert.deepEqual(names, ['ba', 'rel'])
})

test('merge: an empty cache still lists the disk skill', () => {
  assert.deepEqual(mergeDiskSlashNames([], [g('skill', 'claude', 'g-us')], [], 'claude'), ['g-us'])
})

test('merge: no engine picked keeps the cache as is', () => {
  assert.deepEqual(mergeDiskSlashNames([], [g('skill', 'claude', 'g-us')], [p('command', 'codex', 'x')], ''), [])
  assert.deepEqual(mergeDiskSlashNames(['compact'], [g('skill', 'claude', 'g-us')], [], ''), ['compact'])
})

test('merge: no disk items returns the cache unchanged and does not mutate it', () => {
  const cached = Object.freeze(['review', 'compact'])
  const names = mergeDiskSlashNames(cached, [], [], 'claude')
  assert.deepEqual(names, ['review', 'compact'])
  assert.notEqual(names, cached)
  assert.deepEqual(mergeDiskSlashNames(cached, [g('skill', 'claude', 'a')], [], 'claude'), ['review', 'compact', 'a'])
  assert.deepEqual(cached, ['review', 'compact'])
})
