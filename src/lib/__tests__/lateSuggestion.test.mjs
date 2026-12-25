// A warm park announces `run:done` right after `result`, so the run's per-run
// listener is gone when Claude's `prompt_suggestion` follows. The app-wide copy
// (`run:suggestion`) must still put it on the live pane, once.
// Loads the real lateSuggestion store module, imports rewritten to absolute paths
// and `@tauri-apps/api/event` replaced by a stub that records the listener.
// Run: node --test src/lib/__tests__/lateSuggestion.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { register } from 'node:module'
import { fileURLToPath, pathToFileURL } from 'node:url'

// The lib modules import siblings without an extension (Vite style).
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

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'late-suggestion-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
fs.writeFileSync(
  path.join(tmp, 'event.mjs'),
  `export const listeners = []
export async function listen(name, cb) { listeners.push({ name, cb }); return () => {} }`,
)
const file = path.join(tmp, 'lateSuggestion.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/stores/lateSuggestion.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from '@tauri-apps/api/event'", `from '${pathToFileURL(path.join(tmp, 'event.mjs')).href}'`)
  .replace(/from '@\/lib\/(\w+)'/g, (_, m) => `from '${u(`src/lib/${m}.ts`)}'`))

const { listeners } = await import(pathToFileURL(path.join(tmp, 'event.mjs')).href)
const { listenLateSuggestion } = await import(pathToFileURL(file).href)

/** Register the late listener and return its callback. */
async function register1(deps) {
  listeners.length = 0
  await listenLateSuggestion(deps)
  assert.equal(listeners.length, 1)
  assert.equal(listeners[0].name, 'run:suggestion')
  return listeners[0].cb
}

const turn = () => [
  { kind: 'user', text: 'Go' },
  { kind: 'result', is_error: false },
]
const suggestion = (text) => ({ type: 'prompt_suggestion', suggestion: text })

test('a suggestion for a run that no longer listens lands on its last result', async () => {
  const s = { entries: turn() }
  const cb = await register1({ sessions: new Map([['r1', s]]), isListening: () => false })
  cb({ payload: { run_id: 'r1', event: suggestion('x') } })
  assert.equal(s.entries[1].suggestion, 'x')
})

test('a run that still listens applies it from its own stream only', async () => {
  const s = { entries: turn() }
  const before = [...s.entries]
  const cb = await register1({ sessions: new Map([['r1', s]]), isListening: (id) => id === 'r1' })
  cb({ payload: { run_id: 'r1', event: suggestion('x') } })
  assert.deepEqual(s.entries, before)
  s.entries.forEach((e, i) => assert.equal(e, before[i]))
})

test('no live state or a malformed payload changes nothing and does not throw', async () => {
  const s = { entries: turn() }
  const before = [...s.entries]
  const cb = await register1({ sessions: new Map([['r1', s]]), isListening: () => false })
  cb({ payload: { run_id: 'gone', event: suggestion('x') } })
  cb({ payload: { event: suggestion('x') } })
  cb({ payload: { run_id: 'r1', event: { type: 'result', suggestion: 'x' } } })
  cb({ payload: { run_id: 'r1' } })
  cb({ payload: null })
  s.entries.forEach((e, i) => assert.equal(e, before[i]))
  const empty = await register1({ sessions: new Map(), isListening: () => false })
  assert.doesNotThrow(() => empty({ payload: { run_id: 'r1', event: suggestion('x') } }))
})
