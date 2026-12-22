// The phone Controller (controller.html) must stay a plain web page: walk its
// static import graph from src/controller/main.ts and check that no Tauri API
// and no desktop-only i18n entry is reachable, that every namespace its files
// translate is registered by src/i18n/controller.ts, and that its own Tailwind
// sheet scans every shared file it renders. The bundle guard
// (scripts/controller-bundle-guard.mjs) checks the built output; this test
// names the import chain while the code is being written.
// Run: node --test src/lib/__tests__/controllerGraph.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { register } from 'node:module'

const SRC = fileURLToPath(new URL('../../', import.meta.url))
const ENTRY = join(SRC, 'controller', 'main.ts')
const LOCALES_EN = join(SRC, 'i18n', 'locales', 'en')
const CONTROLLER_I18N = join(SRC, 'i18n', 'controller.ts')
const CONTROLLER_CSS = join(SRC, 'controller', 'controller.css')
const LOG = join(SRC, 'components', 'StreamLog.vue')

const rel = (file) => relative(SRC, file).split(sep).join('/')

const EXTS = ['', '.ts', '.vue', '.js', '.mjs']
const EDGE = /(?:import|export)\s[^'"]*?from\s*['"]([^'"]+)['"]|import\s*['"]([^'"]+)['"]|import\(\s*['"]([^'"]+)['"]\s*\)/g
// Type-only imports / re-exports are erased by the compiler: not an edge.
const TYPE_ONLY = /(?:import|export)\s+type\s+(?:\{[^}]*\}|\*\s+as\s+\w+|\w+)\s+from\s*['"][^'"]+['"]/g

/** A specifier → an absolute file, `pkg:<name>` for a package, `missing:<spec>`. */
function resolveSpec(from, spec) {
  const clean = spec.replace(/\?.*$/, '')
  let base
  if (clean.startsWith('@/')) base = join(SRC, clean.slice(2))
  else if (clean.startsWith('.')) base = resolve(dirname(from), clean)
  else return `pkg:${clean}`
  for (const candidate of [...EXTS.map((e) => base + e), join(base, 'index.ts')]) {
    if (existsSync(candidate) && statSync(candidate).isFile()) return candidate
  }
  return `missing:${spec}`
}

/** Every module reachable from the entry; `parent` gives one import chain back to it. */
function walk(entry = ENTRY) {
  const parent = new Map([[entry, null]])
  const queue = [entry]
  while (queue.length) {
    const file = queue.shift()
    if (!/\.(ts|vue|js|mjs)$/.test(file) || file.includes(':')) continue
    const code = readFileSync(file, 'utf8').replace(TYPE_ONLY, '')
    for (const m of code.matchAll(EDGE)) {
      const target = resolveSpec(file, m[1] ?? m[2] ?? m[3])
      if (parent.has(target)) continue
      parent.set(target, file)
      queue.push(target)
    }
  }
  return parent
}

function chain(parent, node) {
  const out = []
  for (let n = node; n; n = parent.get(n)) out.unshift(n.startsWith(SRC) ? rel(n) : n)
  return out.join(' → ')
}

const graph = walk()
const files = [...graph.keys()].filter((f) => f.startsWith(SRC) && /\.(ts|vue)$/.test(f))

const FORBIDDEN = [
  (n) => n.startsWith('pkg:@tauri-apps/'),
  (n) => n === join(SRC, 'lib', 'tauri.ts'),
  (n) => n === join(SRC, 'i18n', 'index.ts'),
]

test('the controller graph reaches no Tauri API and not the desktop i18n', () => {
  const missing = [...graph.keys()].filter((n) => n.startsWith('missing:'))
  assert.deepEqual(missing.map((n) => `${n} (from ${rel(graph.get(n))})`), [])
  const bad = [...graph.keys()].filter((n) => FORBIDDEN.some((f) => f(n)))
  assert.deepEqual(bad.map((n) => chain(graph, n)), [])
  // The walk itself works: it found the log the phone renders.
  assert.ok(files.includes(join(SRC, 'components', 'StreamLog.vue')))
})

test('the phone shows worker cards display-only; the desktop part adds the buttons', () => {
  // The controller has no Pinia: a store call while the cards mount would throw there.
  const cards = readFileSync(join(SRC, 'components', 'conductor', 'WorkerResultCards.vue'), 'utf8')
  assert.doesNotMatch(cards, /@\/stores\/|useRunSession|useWorkerMerge|<Button\b/)
  const log = readFileSync(LOG, 'utf8')
  assert.match(log, /<component :is="desktop\?\.WorkerResultCards \?\? WorkerResultCards" v-else-if="entry\.kind === 'worker_results'"/)
  const parts = readFileSync(join(SRC, 'components', 'streamLogDesktopParts.ts'), 'utf8')
  assert.match(parts, /WorkerResultCards: WorkerResultCardsDesktop,/)
})

// ── i18n ──────────────────────────────────────────────────────────────────

const ALL_NAMESPACES = readdirSync(LOCALES_EN).filter((f) => f.endsWith('.json')).map((f) => f.slice(0, -5))
// Literal keys at the call site. A key passed through a variable (a key map, a
// builder) is caught by the literal scan of case 4 ("no key literal"). Unseen:
// a namespace not written as a literal anywhere (joined at run time, or from data).
// `<any name>.global.t(` also covers an alias of the instance (`const i = i18n`).
const T_CALL = /(?<![\w$.])(?:\$?t|te|[\w$]+\.global\.te?)\(\s*['"`]([\w-]+)\./g

/** Namespace → the files (repo-relative) whose code names a key in it. */
function namespacesUsed(list) {
  const used = new Map()
  for (const file of list) {
    const code = readFileSync(file, 'utf8')
    for (const m of code.matchAll(T_CALL)) {
      if (!used.has(m[1])) used.set(m[1], new Set())
      used.get(m[1]).add(rel(file))
    }
  }
  return used
}

/** The namespaces listed in the `en` glob of src/i18n/controller.ts. */
function registeredNamespaces(source = readFileSync(CONTROLLER_I18N, 'utf8')) {
  const globs = [...source.matchAll(/import\.meta\.glob\(\s*['"]([^'"]+)['"]/g)].map((m) => m[1])
  assert.equal(globs.length, 1, 'one literal glob')
  const m = /^\.\/locales\/en\/\{([\w,]+)\}\.json$/.exec(globs[0])
  assert.ok(m, `glob is en-only with a {name,…} list: ${globs[0]}`)
  return m[1].split(',')
}

function unregistered(used, registered) {
  return [...used].filter(([ns]) => !registered.includes(ns)).map(([ns, where]) => `${ns}: ${[...where].join(', ')}`)
}

test('every namespace the controller graph translates is registered for the controller', () => {
  const registered = registeredNamespaces()
  for (const ns of registered) assert.ok(ALL_NAMESPACES.includes(ns), `locales/en/${ns}.json exists (exact case)`)
  const used = namespacesUsed(files)
  assert.deepEqual(unregistered(used, registered), [])
  // The check bites: drop a namespace the log uses and it is reported.
  const missing = unregistered(used, registered.filter((ns) => ns !== 'streamLog'))
  assert.equal(missing.length, 1)
  assert.match(missing[0], /^streamLog: .*components\/StreamLog\.vue/)
})

// Keys that reach `t` another way (an alias, a key map, a key builder) are
// still string literals somewhere in the graph: '<ns>.<key>' with the key in
// locales/en, or a template prefix `<ns>.…${`. Only an unregistered namespace
// is reported; these two are desktop-only and never translated on the phone.
const LITERAL_ALLOW = new Set([
  'lib/featureGate.ts: menu.newNote', // the tray's quick action
  'lib/selectionSurface.ts: selection.translate', // a comment
])
const KEY_LITERAL = /['"`]([a-zA-Z]+)\.([\w.]*?)(\$\{|['"`])/g

function hasKey(ns, key) {
  let node = JSON.parse(readFileSync(join(LOCALES_EN, `${ns}.json`), 'utf8'))
  for (const part of key.split('.')) {
    if (node == null || typeof node !== 'object') return false
    node = node[part]
  }
  return node !== undefined
}

function unregisteredLiterals(list, registered) {
  const hits = []
  for (const file of list) {
    for (const m of readFileSync(file, 'utf8').matchAll(KEY_LITERAL)) {
      const [, ns, key, end] = m
      if (!ALL_NAMESPACES.includes(ns) || registered.includes(ns)) continue
      const hit = `${rel(file)}: ${ns}.${key}`
      if (end === '${' || hasKey(ns, key)) hits.push(hit)
    }
  }
  return hits
}

test('no key literal in the controller graph belongs to a namespace the controller lacks', () => {
  const registered = registeredNamespaces()
  const graphFiles = files.filter((f) => !f.startsWith(join(SRC, 'i18n') + sep))
  const hits = unregisteredLiterals(graphFiles, registered)
  assert.deepEqual(hits.filter((h) => !LITERAL_ALLOW.has(h)), [])
  // An allowlist entry no longer found is stale: drop it.
  assert.deepEqual([...LITERAL_ALLOW].filter((a) => !hits.includes(a)), [])
})

test('the controller loads its own en-only messages, the desktop keeps en + vi', () => {
  const main = readFileSync(ENTRY, 'utf8')
  assert.match(main, /from '@\/i18n\/controller'/)
  assert.doesNotMatch(main, /from '@\/i18n'/)
  // Messages are registered before any controller module runs.
  assert.ok(main.indexOf("'@/i18n/controller'") < main.indexOf("from './App.vue'"))
  const controllerI18n = readFileSync(CONTROLLER_I18N, 'utf8')
  assert.doesNotMatch(controllerI18n, /locales\/vi/)
  const desktop = readFileSync(join(SRC, 'i18n', 'index.ts'), 'utf8')
  assert.match(desktop, /import\.meta\.glob\(\s*'\.\/locales\/en\/\*\.json'/)
  assert.match(desktop, /import\.meta\.glob\(\s*'\.\/locales\/vi\/\*\.json'/)
})

// ── CSS ───────────────────────────────────────────────────────────────────

/** True when every segment of `abs` under SRC matches the on-disk name exactly. */
function exactCase(abs) {
  let dir = SRC
  for (const part of relative(SRC, abs).split(sep)) {
    if (!readdirSync(dir).includes(part)) return false
    dir = join(dir, part)
  }
  return true
}

test('the controller Tailwind sheet scans every shared file the controller renders', () => {
  const css = readFileSync(CONTROLLER_CSS, 'utf8')
  assert.match(css, /@import "tailwindcss" source\(none\);/)
  assert.match(css, /@import "\.\.\/assets\/main\.css";/)
  const sources = [...css.matchAll(/@source "([^"]+)";/g)].map((m) => resolve(dirname(CONTROLLER_CSS), m[1]))
  assert.ok(sources.length > 0)
  for (const s of sources) assert.ok(exactCase(s), `@source path matches the disk case: ${rel(s)}`)
  const covered = (f) => sources.some((s) => f === s || f.startsWith(s.endsWith(sep) ? s : s + sep))
  // i18n modules hold no markup; everything else may build class names.
  const shared = files.filter((f) => !f.startsWith(join(SRC, 'i18n') + sep))
  assert.deepEqual(shared.filter((f) => !covered(f)).map(rel), [])
})

// ── Both engines ─────────────────────────────────────────────────────────

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

const se = (event) => ({ type: 'stream_event', event, parent_tool_use_id: null })
const use = (id, name, input) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input }] } })
const result = (id, content, isError = false) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: isError }] } })
const todos = [{ content: 'Write the test', status: 'in_progress', activeForm: 'Writing the test' }]
// A conductor's worker cards (the record the app writes; any engine can conduct).
const workerCards = { type: '_puppeteer_worker_results', nudge: false, workers: [{ id: 'w1', title: 'Fix', status: 'done', finished_at: 'f' }] }

// Claude: SDK messages as the Claude sidecar forwards them.
const claudeTurn = [
  { type: 'system', subtype: 'init', session_id: 's1', model: 'claude-sonnet-4-5', cwd: '/w', tools: ['Bash', 'Edit', 'TodoWrite'] },
  { type: 'user', message: { role: 'user', content: 'Fix the test' } },
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'Look first' }] } },
  use('b1', 'Bash', { command: 'pnpm test', description: 'Run tests' }),
  result('b1', 'Error: 1 failing', true),
  use('t1', 'TodoWrite', { todos }),
  result('t1', 'Todos updated'),
  use('e1', 'Edit', { file_path: '/w/a.ts', old_string: 'a', new_string: 'b' }),
  result('e1', 'ok'),
  use('a1', 'Task', { subagent_type: 'general-purpose', description: 'Check', prompt: 'Check it' }),
  result('a1', 'done'),
  { type: 'system', subtype: 'compact_boundary', compact_metadata: { trigger: 'auto', pre_tokens: 1000 } },
  workerCards,
  { type: 'assistant', message: { id: 'm1', role: 'assistant', content: [{ type: 'text', text: 'Fixed.' }] } },
  { type: 'result', subtype: 'error_during_execution', is_error: true, num_turns: 1 },
]

// Codex: the items the Codex sidecar translates (see streamEventsCodex.test.mjs).
const codexTurn = [
  { type: 'system', subtype: 'init', session_id: 'thread', model: 'gpt-5', cwd: '/w', tools: ['Bash', 'Edit'] },
  se({ type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '' } }),
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'Look around' }] } },
  use('c1', 'Bash', { command: 'ls', description: 'ls' }),
  result('c1', 'a.txt\n'),
  use('f1', 'Edit', { file_path: '/w/a.ts', old_string: 'a', new_string: 'b' }),
  result('f1', 'ok'),
  use('plan-0', 'TodoWrite', { todos }),
  result('plan-0', 'Plan updated.'),
  use('k1', 'Task', { subagent_type: 'spawnAgent', description: 'spawnAgent · gpt-5 · t2', prompt: 'Check the tests' }),
  result('k1', 't2: completed — All green'),
  { type: 'system', subtype: 'api_retry', attempt: 1, max_retries: 5, retry_delay_ms: 0, error_status: 502, error: 'responseStreamDisconnected' },
  workerCards,
  { type: 'assistant', message: { id: 'codex-1', role: 'assistant', content: [{ type: 'text', text: 'Hello' }] } },
  { type: 'result', subtype: 'success', num_turns: 1, model: 'gpt-5' },
]

/** StreamLog's import bindings (default and named) → the file each comes from. */
function logBindings(log) {
  const out = new Map()
  for (const m of log.matchAll(/import\s+(?!type\s)([^'"]*?)\s+from\s*'([^']+)'/g)) {
    const file = resolveSpec(LOG, m[2])
    if (!file.startsWith(SRC)) continue
    const clause = m[1].replace(/\btype\s+\w+(?:\s+as\s+\w+)?/g, '')
    for (const n of clause.replace(/[{}]/g, ' ').split(/[\s,]+/)) {
      const name = n.includes(' as ') ? n.split(' as ')[1] : n
      if (/^[A-Za-z_$][\w$]*$/.test(name) && name !== 'as' && name !== '*') out.set(name, file)
    }
    const alias = /\*\s+as\s+(\w+)/.exec(m[1])
    if (alias) out.set(alias[1], file)
  }
  return out
}

/**
 * The namespaces StreamLog renders for an entry: its `t(…)` calls in the
 * template branches whose `entry.kind === '<kind>'` test matches, plus every
 * module those branches name (a `<Tag>`, a `<component :is>`, a helper call),
 * walked to its whole import graph.
 */
function namespacesForKind(kind, log = readFileSync(LOG, 'utf8')) {
  const template = log.slice(log.indexOf('<template>'))
  // Each branch from its tag's `<` (the `:is` may come before the test) to the next branch.
  const starts = [...template.matchAll(/entry\.kind === '/g)].map((m) => template.lastIndexOf('<', m.index))
  const parts = starts
    .map((at, i) => template.slice(at, starts[i + 1] ?? template.length))
    .filter((p) => p.includes(`entry.kind === '${kind}'`))
  assert.ok(parts.length > 0, `StreamLog renders kind ${kind}`)
  const bindings = logBindings(log)
  const named = new Set()
  for (const p of parts) for (const m of p.matchAll(/[A-Za-z_$][\w$]*/g)) if (bindings.has(m[0])) named.add(bindings.get(m[0]))
  const reached = new Set()
  for (const file of named) for (const f of walk(file).keys()) if (f.startsWith(SRC) && /\.(ts|vue)$/.test(f)) reached.add(f)
  const used = new Set()
  for (const p of parts) for (const m of p.matchAll(T_CALL)) used.add(m[1])
  for (const ns of namespacesUsed([...reached]).keys()) used.add(ns)
  return { used, reached }
}

for (const [engine, turn] of [['Claude', claudeTurn], ['Codex', codexTurn]]) {
  test(`a ${engine} run renders with namespaces the controller registers`, () => {
    const state = createStreamState()
    for (const e of turn) applyStreamEvent(state, e)
    const kinds = new Set(state.entries.map((e) => e.kind))
    for (const k of ['tool', 'text', 'thinking', 'worker_results']) assert.ok(kinds.has(k), `${engine} produced a ${k} entry`)
    const registered = registeredNamespaces()
    const missing = []
    for (const kind of kinds) {
      if (kind === 'result') continue // shown by the run header, not the log
      for (const ns of namespacesForKind(kind).used) if (!registered.includes(ns)) missing.push(`${kind}: ${ns}`)
    }
    assert.deepEqual(missing, [])
    // The phone's worker cards (the light part, not the desktop one) are followed.
    const cards = namespacesForKind('worker_results')
    assert.ok(cards.reached.has(join(SRC, 'components', 'conductor', 'WorkerResultCards.vue')))
    assert.ok(cards.used.has('conductor'))
  })
}
