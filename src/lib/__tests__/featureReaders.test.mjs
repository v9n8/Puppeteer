// Every switch the app stores has code that reads it: each feature prop of the
// backend registry (src-tauri/src/features/mod.rs), each ENTRY_FEATURES key of
// lib/featureGate.ts, and each key of the Settings form (useSettingsForm.ts). A
// switch nobody reads turns nothing off, so the user flips it for nothing.
//
// A reader is any source file under src/, src-tauri/src/ or sidecar*/ that names
// the id, other than the place that declares it, tests and i18n. Rust test modules
// (`#[cfg(test)] mod … { … }`) and comment lines are cut out first: a comment that
// names an id reads nothing.
// Run: node --test src/lib/__tests__/featureReaders.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = fileURLToPath(new URL('../../../', import.meta.url))

/**
 * Ids allowed to have no reader, with why. An entry that gains a reader fails the
 * test too, so the list never keeps stale names.
 */
const ALLOWED_NO_READER = {
  'sessions.core': 'core prop: locked on, there is nothing to switch off',
  'library.skills': 'core prop: locked on, there is nothing to switch off',
  'library.rules': 'core prop: locked on, there is nothing to switch off',
  'library.mcp': 'core prop: locked on, there is nothing to switch off',
  'code_hosting.issue_pr_runs': 'core prop: locked on, there is nothing to switch off',
  'text_tools.selection.save_todo': 'the Save as todo button is gone; the prop leaves the backend registry with the todos tables',
}

const SKIP_DIRS = new Set(['node_modules', 'target', 'dist', '__tests__', 'locales', 'test-fixtures'])
const TEST_FILE = /^test-|\.test\.m?[jt]s$|(^|_)tests?(_[a-z]+)?\.rs$/

function walk(dir, out = []) {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, e.name)
    if (e.isDirectory()) {
      if (!SKIP_DIRS.has(e.name)) walk(path, out)
    } else if (/\.(rs|ts|vue|mjs|js)$/.test(e.name) && !TEST_FILE.test(e.name)) {
      out.push(path)
    }
  }
  return out
}

/** `text` without its inline Rust test modules. */
function withoutRustTests(text) {
  const start = /^#\[cfg\(test\)\]\n(?:#\[[^\n]*\]\n)*mod \w+ \{$/m
  for (let m = start.exec(text); m; m = start.exec(text)) {
    const end = text.indexOf('\n}\n', m.index)
    text = text.slice(0, m.index) + (end < 0 ? '' : text.slice(end + 3))
  }
  return text
}

/** `text` without its comment lines: those starting with `//`, `/*`, `*`, `# ` or `<!--`. */
const withoutCommentLines = (text) =>
  text
    .split('\n')
    .filter((line) => !/^\s*(?:\/\/|\/\*|\*|# |<!--)/.test(line))
    .join('\n')

const read = (rel) => readFileSync(join(ROOT, rel), 'utf8')
const escape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/** [path from the repo root, text] of every source file a reader may live in. */
const SOURCES = ['src', 'src-tauri/src', ...readdirSync(ROOT).filter((n) => n.startsWith('sidecar'))]
  .flatMap((dir) => walk(join(ROOT, dir)))
  .map((file) => {
    const rel = relative(ROOT, file).split('\\').join('/')
    const text = read(rel).replace(/\r\n/g, '\n')
    return [rel, withoutCommentLines(rel.endsWith('.rs') ? withoutRustTests(text) : text)]
  })

/** Paths among `sources` whose text matches `re`. */
const readersOf = (re, sources) => sources.filter(([, text]) => re.test(text)).map(([rel]) => rel)

/** Full ids (`module.prop`) of every prop in the backend registry. */
function registryProps() {
  const src = read('src-tauri/src/features/mod.rs')
  const start = src.indexOf('pub static MODULES')
  const body = src.slice(start, src.indexOf('\n];', start))
  return body
    .split(/\bModule \{/)
    .slice(1)
    .flatMap((chunk) => {
      const module = /\bid: "([^"]+)"/.exec(chunk)[1]
      return [...chunk.matchAll(/\b(?:on|off|core|opt_in)\("([^"]+)"\)/g)].map((m) => `${module}.${m[1]}`)
    })
}

/** Keys of the ENTRY_FEATURES table, read from the source like the other ids. */
function entryKeys() {
  const src = read('src/lib/featureGate.ts')
  const start = src.indexOf('export const ENTRY_FEATURES = {')
  return [...src.slice(start, src.indexOf('} as const', start)).matchAll(/^\s+'([^']+)':/gm)].map((m) => m[1])
}

/** Keys of the Settings form's `settings` block. */
function settingKeys() {
  const src = read('src/components/settings/useSettingsForm.ts')
  const start = src.indexOf('const settings = ref<AppSettings>({')
  return [...src.slice(start, src.indexOf('\n  })', start)).matchAll(/^\s+'?([a-z0-9_.]+)'?:/gm)].map((m) => m[1])
}

/** Ids among `ids` whose readers break the ALLOWED_NO_READER rule. */
function problems(ids, readers) {
  const out = []
  for (const id of ids) {
    const found = readers(id)
    if (id in ALLOWED_NO_READER) {
      if (found.length) out.push(`${id}: listed in ALLOWED_NO_READER but read by ${found.join(', ')}; drop the exception`)
    } else if (!found.length) {
      out.push(`${id}: nothing reads it`)
    }
  }
  return out
}

test('every feature prop is read outside the registry', () => {
  const props = registryProps()
  assert.ok(props.length >= 50, `parsed ${props.length} props from features/mod.rs`)
  assert.ok(props.includes('library.groups') && props.includes('text_tools.selection.save_note'))
  const sources = SOURCES.filter(([rel]) => rel !== 'src-tauri/src/features/mod.rs')
  // `'library.groups'`, or its settings key `"feature.library.groups"`.
  const readers = (id) => readersOf(new RegExp(`['"\`](?:feature\\.)?${escape(id)}['"\`]`), sources)
  assert.deepEqual(problems(props, readers), [])
})

test('every ENTRY_FEATURES key is used outside featureGate.ts', () => {
  const keys = entryKeys()
  assert.ok(keys.length >= 6, `parsed ${keys.length} entries`)
  const sources = SOURCES.filter(([rel]) => rel.startsWith('src/') && rel !== 'src/lib/featureGate.ts')
  const readers = (key) => readersOf(new RegExp(`['"\`]${escape(key)}['"\`]`), sources)
  assert.deepEqual(problems(keys, readers), [])
})

test('every Settings form key is read outside the Settings screens', () => {
  const keys = settingKeys()
  assert.ok(keys.length >= 30, `parsed ${keys.length} setting keys`)
  assert.ok(keys.includes('routing.policy_enabled') && keys.includes('archive_auto_days'))
  // The screens that write the keys, the generic get / set and the backup are not readers;
  // nor is a type declaring the key.
  const writers = /^src\/components\/settings\/|^src-tauri\/src\/commands\/settings(_backup[a-z_]*)?\.rs$/
  const sources = SOURCES.filter(([rel]) => !writers.test(rel)).map(([rel, text]) => [
    rel,
    text.replace(/export interface AppSettings \{[\s\S]*?\n\}/g, ''),
  ])
  const readers = (key) => readersOf(new RegExp(`['"\`]${escape(key)}['"\`]|\\b${escape(key)}\\b`), sources)
  assert.deepEqual(problems(keys, readers), [])
})

test('ALLOWED_NO_READER names only ids that exist', () => {
  const known = new Set([...registryProps(), ...entryKeys(), ...settingKeys()])
  for (const [id, why] of Object.entries(ALLOWED_NO_READER)) {
    assert.ok(known.has(id), `${id} is not a prop, entry or setting key`)
    assert.ok(why.trim(), `${id} needs a reason`)
  }
})
