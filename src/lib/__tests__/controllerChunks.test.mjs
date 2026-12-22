// Unit tests for scripts/controller-chunks.mjs (one chunk for the code the phone's
// controller.html shares with the desktop app), on a fake Rollup module graph:
// each module is a list of top-level AST nodes, the way Rollup's ModuleInfo.ast has them.
// Run: node --test src/lib/__tests__/controllerChunks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import {
  CONTROLLER_SHARED_CHUNK, controllerSharedChunk, importGraph, moduleShape, usedModules,
} from '../../../scripts/controller-chunks.mjs'

const id = (name) => ({ type: 'Identifier', name })
const src = (value) => ({ value })
const named = (local, imported = local) => ({ type: 'ImportSpecifier', local: id(local), imported: id(imported) })
const def = (local) => ({ type: 'ImportDefaultSpecifier', local: id(local) })
const ns = (local) => ({ type: 'ImportNamespaceSpecifier', local: id(local) })
const imp = (source, ...specifiers) => ({ type: 'ImportDeclaration', source: src(source), specifiers })
const reexport = (source, ...pairs) => ({
  type: 'ExportNamedDeclaration', declaration: null, source: src(source),
  specifiers: pairs.map(([local, exported = local]) => ({ local: id(local), exported: id(exported) })),
})
const exportNames = (...names) => ({
  type: 'ExportNamedDeclaration', declaration: null, source: null,
  specifiers: names.map((n) => ({ local: id(n), exported: id(n) })),
})
const exportAll = (source, exported) => ({ type: 'ExportAllDeclaration', source: src(source), exported: exported ? id(exported) : null })
const exportConst = (name) => ({
  type: 'ExportNamedDeclaration', source: null, specifiers: [],
  declaration: { type: 'VariableDeclaration', declarations: [{ id: id(name) }] },
})
const exportDefault = { type: 'ExportDefaultDeclaration' }
const code = { type: 'ExpressionStatement' }

/** A fake `getModuleInfo` (import sources are the module ids) that counts its calls. */
function graph(modules) {
  const infos = {}
  for (const [name, { body, dynamic = [], exports = [] }] of Object.entries(modules)) {
    const importedIds = [...new Set(body.filter((n) => n.source).map((n) => n.source.value))]
    infos[name] = { id: name, ast: { body }, importedIds, dynamicallyImportedIds: dynamic, exports, isExternal: false }
  }
  const getModuleInfo = (name) => {
    getModuleInfo.calls++
    return infos[name] ?? null
  }
  getModuleInfo.calls = 0
  return getModuleInfo
}

// controller.html → main → uses Button from the ui barrel and `invoke` through a
// tauri-style re-export; the barrel also re-exports a DatePicker (with a style
// block) the phone never takes. The app takes Button, DatePicker and a lazy view.
const G = graph({
  'controller.html': { body: [imp('ctl/main')] },
  'ctl/main': { body: [imp('ui/index', named('Button')), imp('lib/tauri', named('invoke')), imp('ctl/only', named('x')), code] },
  'ctl/only': { body: [exportConst('x')] },
  'ui/index': { body: [reexport('ui/Button', ['default', 'Button']), reexport('ui/DatePicker', ['default', 'DatePicker'])] },
  'ui/Button': { body: [imp('vue', named('h')), exportDefault] },
  'ui/DatePicker': { body: [imp('ui/DatePicker.css'), imp('date-lib', named('parse')), exportDefault] },
  'ui/DatePicker.css': { body: [] },
  'date-lib': { body: [exportConst('parse')] },
  'lib/tauri': { body: [imp('tauri/core', named('invoke')), exportNames('invoke')] },
  'tauri/core': { body: [exportConst('invoke')] },
  vue: { body: [exportAll('runtime-dom')], exports: ['h'] },
  'runtime-dom': { body: [exportConst('h')], exports: ['h'] },
  'index.html': { body: [imp('app/main')] },
  'app/main': { body: [imp('ui/index', named('Button'), named('DatePicker')), imp('lib/tauri', named('invoke')), code], dynamic: ['app/View'] },
  'app/View': { body: [imp('vue', named('h')), exportDefault] },
})
const ENTRIES = { appEntry: 'index.html', controllerEntry: 'controller.html' }

test('moduleShape: imports, re-exports (direct and through an import), star exports, local exports', () => {
  const s = moduleShape({ ast: { body: [imp('a', def('A'), ns('B')), reexport('b', ['y', 'z']), imp('c'), exportNames('A'), exportAll('d'), exportAll('e', 'E'), exportConst('k')] }, importedIds: ['/a', '/b', '/c', '/d', '/e'] })
  assert.deepEqual(s.imports, [{ dep: '/a', name: 'default' }, { dep: '/a', name: '*' }])
  assert.deepEqual(s.sideEffects, ['/c'])
  assert.deepEqual([...s.reexports], [['z', { dep: '/b', name: 'y' }], ['A', { dep: '/a', name: 'default' }], ['E', { dep: '/e', name: '*' }]])
  assert.deepEqual(s.stars, ['/d'])
  assert.deepEqual([...s.locals], ['k'])
  assert.equal(s.ownCode, true)
})

test('moduleShape: a pure re-export module has no own code; no AST or a source / id mismatch → null', () => {
  assert.equal(moduleShape({ ast: { body: [imp('a', named('x')), exportNames('x')] }, importedIds: ['/a'] }).ownCode, false)
  assert.equal(moduleShape({ ast: null, importedIds: [] }), null)
  assert.equal(moduleShape({ ast: { body: [imp('a'), imp('b')] }, importedIds: ['/a'] }), null)
})

test('a barrel is followed only for the names taken: the phone gets Button, not the DatePicker or its date library', () => {
  const used = usedModules(G, 'controller.html', false)
  assert.ok(used.has('ui/Button'))
  assert.ok(used.has('runtime-dom'), 'star export followed to the module that has the name')
  assert.ok(!used.has('ui/DatePicker'))
  assert.ok(!used.has('date-lib'))
})

test('pure re-export modules never count: `invoke` comes from tauri/core, not lib/tauri', () => {
  const used = usedModules(G, 'controller.html', false)
  assert.ok(used.has('tauri/core'))
  assert.ok(!used.has('lib/tauri'))
  assert.ok(!used.has('ui/index'))
})

test('the effect imports of every module on the import graph run (as Rollup keeps a dropped component\'s style)', () => {
  assert.ok(usedModules(G, 'controller.html', false).has('ui/DatePicker.css'))
})

test('dynamic imports are followed only when asked', () => {
  assert.ok(!usedModules(G, 'index.html', false).has('app/View'))
  assert.ok(usedModules(G, 'index.html', true).has('app/View'))
  assert.deepEqual([...importGraph(G, 'index.html', false)].includes('app/View'), false)
  assert.ok(importGraph(G, 'index.html', true).has('app/View'))
})

test('the shared chunk holds what both sides run; controller-only and app-only code keep their places', () => {
  const chunk = controllerSharedChunk(ENTRIES)
  const nameOf = (m) => chunk(m, { getModuleInfo: G })
  for (const m of ['ui/Button', 'runtime-dom', 'tauri/core', 'ui/DatePicker.css']) assert.equal(nameOf(m), CONTROLLER_SHARED_CHUNK, m)
  for (const m of ['ctl/only', 'ctl/main', 'controller.html', 'ui/DatePicker', 'date-lib', 'app/View', 'app/main', 'lib/tauri', 'ui/index']) {
    assert.equal(nameOf(m), undefined, m)
  }
})

test('the shared set is computed once per build', () => {
  const chunk = controllerSharedChunk(ENTRIES)
  chunk('ui/Button', { getModuleInfo: G })
  const calls = G.calls
  for (const m of ['vue', 'date-lib', 'ctl/only']) chunk(m, { getModuleInfo: G })
  assert.equal(G.calls, calls)
})

test('a module imported only for a name it re-exports still runs its top-level calls (shared locale JSON)', () => {
  // The DV-36 shape: the phone imports `{ i18n }` from i18n/controller, which re-exports it from i18n/core
  // and registers its locale files (eager glob = namespace imports) in a top-level call.
  const J = graph({
    'controller.html': { body: [imp('ctl/main')] },
    'ctl/main': { body: [imp('i18n/controller', named('i18n')), code] },
    'i18n/controller': { body: [reexport('i18n/core', ['i18n']), imp('i18n/core', named('registerMessages')), imp('en/run.json', ns('run')), code] },
    'i18n/core': { body: [exportConst('i18n'), exportConst('registerMessages')] },
    'en/run.json': { body: [exportDefault] },
    'en/settings.json': { body: [exportDefault] },
    'i18n/types': { body: [exportConst('LOCALES')] },
    'i18n/index': { body: [reexport('i18n/types', ['LOCALES']), imp('i18n/core', named('registerMessages')), imp('en/run.json', ns('run')), imp('en/settings.json', ns('settings')), code] },
    'index.html': { body: [imp('app/main')] },
    'app/main': { body: [imp('i18n/index', named('LOCALES')), code] },
  })
  const chunk = controllerSharedChunk(ENTRIES)
  const nameOf = (m) => chunk(m, { getModuleInfo: J })
  assert.equal(nameOf('en/run.json'), CONTROLLER_SHARED_CHUNK)
  assert.equal(nameOf('i18n/core'), CONTROLLER_SHARED_CHUNK)
  assert.equal(nameOf('en/settings.json'), undefined, 'a namespace only the app registers stays out')
  assert.equal(nameOf('i18n/types'), undefined)
  // A module that only declares is still run for a re-exported name only when that name is its own.
  assert.equal(moduleShape({ ast: { body: [exportConst('a'), reexport('b', ['c'])] }, importedIds: ['/b'] }).effects, false)
})

test('Windows entry paths (backslashes) find the forward-slash module ids', () => {
  const W = graph({
    'C:/repo/index.html': { body: [imp('C:/repo/src/shared')] },
    'C:/repo/controller.html': { body: [imp('C:/repo/src/shared')] },
    'C:/repo/src/shared': { body: [code] },
  })
  const chunk = controllerSharedChunk({ appEntry: 'C:\\repo\\index.html', controllerEntry: 'C:\\repo\\controller.html' })
  assert.equal(chunk('C:/repo/src/shared', { getModuleInfo: W }), CONTROLLER_SHARED_CHUNK)
})

test('an entry missing from the graph, or nothing shared, fails the build instead of splitting nothing', () => {
  const missing = controllerSharedChunk({ appEntry: 'index.html', controllerEntry: 'elsewhere/controller.html' })
  assert.throws(() => missing('ui/Button', { getModuleInfo: G }), /entry elsewhere\/controller\.html is not in the module graph/)
  const apart = graph({
    'index.html': { body: [imp('app')] }, app: { body: [code] },
    'controller.html': { body: [imp('ctl')] }, ctl: { body: [code] },
  })
  const none = controllerSharedChunk(ENTRIES)
  assert.throws(() => none('app', { getModuleInfo: apart }), /controller\.html shares no module with index\.html/)
})

test('vite.config wires the shared chunk and turns off pulling in its imports', () => {
  const config = readFileSync(new URL('../../../vite.config.ts', import.meta.url), 'utf8')
  assert.match(config, /^import \{ controllerSharedChunk \} from '\.\/scripts\/controller-chunks\.mjs'$/m)
  assert.match(config, /input: \{ main: appEntry, controller: controllerEntry \},/)
  assert.match(config, /manualChunks: controllerSharedChunk\(\{ appEntry, controllerEntry \}\),\s*onlyExplicitManualChunks: true,/)
})
