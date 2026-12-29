#!/usr/bin/env node
// Node's compile cache for the Claude sidecar. Part A drives compile-cache.mjs
// with a fake `node:module`: a Node without enableCompileCache (< 22.1) or a
// cache that cannot open must leave the sidecar running and print nothing to
// stdout; the cache folder is the user's own on every OS, never Linux's shared
// /tmp; the copies in sidecar-codex/ and sidecar-mcp/lib/ match this one.
// Part B starts the real index.mjs under the mock SDK with home and temp dirs
// in a fresh folder: the cache must hold the sidecar's modules (so it was on
// before they compiled), in the home side, and stdout must carry only NDJSON.
//
// Run: node test-compile-cache.mjs   (from the sidecar/ dir)
import './test-env.mjs'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs'
import * as nodeModule from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import assert from 'node:assert/strict'
import { cacheDirFor, startCompileCache } from './compile-cache.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const FAILED = 0
const ENABLED = 1
const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

// ── Part A: the helper alone ───────────────────────────────────────────────

const fakeModule = (enable) => ({ enableCompileCache: enable, constants: { compileCacheStatus: { FAILED, ENABLED } } })

await check('no enableCompileCache: runs on silently', () => {
  const warns = []
  assert.equal(startCompileCache({}, (m) => warns.push(m)), null)
  assert.deepEqual(warns, [])
})

await check('enabled: called once with the folder, no warning', () => {
  const calls = []
  const warns = []
  const r = startCompileCache(fakeModule((...a) => { calls.push(a); return { status: ENABLED, directory: '/c' } }), (m) => warns.push(m), '/c')
  assert.deepEqual(calls, [['/c']])
  assert.equal(r.status, ENABLED)
  assert.deepEqual(warns, [])
})

await check('no safe folder: cache stays off, silently', () => {
  const calls = []
  const warns = []
  assert.equal(startCompileCache(fakeModule((...a) => calls.push(a)), (m) => warns.push(m), null), null)
  assert.deepEqual(calls, [])
  assert.deepEqual(warns, [])
})

await check('cannot open: reported on warn, not thrown', () => {
  const warns = []
  const r = startCompileCache(fakeModule(() => ({ status: FAILED, message: 'EACCES' })), (m) => warns.push(m), '/c')
  assert.equal(r.status, FAILED)
  assert.equal(warns.length, 1)
  assert.match(warns[0], /EACCES/)
})

await check('throws: reported on warn, sidecar goes on', () => {
  const warns = []
  const r = startCompileCache(fakeModule(() => { throw new Error('boom') }), (m) => warns.push(m), '/c')
  assert.equal(r, null)
  assert.equal(warns.length, 1)
  assert.match(warns[0], /boom/)
})

const ID = 'io.github.v9n8.puppeteer'

await check('cache folder: macOS ~/Library/Caches, else the per-user temp dir', () => {
  assert.equal(cacheDirFor('darwin', {}, '/Users/u', '/var/folders/x/T'), `/Users/u/Library/Caches/${ID}/node-compile-cache`)
  assert.equal(cacheDirFor('darwin', {}, '', '/var/folders/x/T'), `/var/folders/x/T/${ID}/node-compile-cache`)
})

await check('cache folder: Windows %LOCALAPPDATA%, else %TEMP%', () => {
  assert.equal(cacheDirFor('win32', { LOCALAPPDATA: 'C:\\Users\\Zoë Ng\\AppData\\Local' }, 'C:\\Users\\Zoë Ng', 'C:\\T'), `C:\\Users\\Zoë Ng\\AppData\\Local\\${ID}\\node-compile-cache`)
  assert.equal(cacheDirFor('win32', {}, 'C:\\Users\\u', 'C:\\Users\\u\\AppData\\Local\\Temp'), `C:\\Users\\u\\AppData\\Local\\Temp\\${ID}\\node-compile-cache`)
  assert.equal(cacheDirFor('win32', { LOCALAPPDATA: 'Local' }, 'C:\\Users\\u', 'D:\\T'), `D:\\T\\${ID}\\node-compile-cache`)
})

await check('cache folder: Linux $XDG_CACHE_HOME, else ~/.cache, never the shared /tmp', () => {
  assert.equal(cacheDirFor('linux', { XDG_CACHE_HOME: '/home/u/.xdg' }, '/home/u', '/tmp'), `/home/u/.xdg/${ID}/node-compile-cache`)
  assert.equal(cacheDirFor('linux', {}, '/home/u', '/tmp'), `/home/u/.cache/${ID}/node-compile-cache`)
  assert.equal(cacheDirFor('linux', { XDG_CACHE_HOME: 'rel' }, '/home/u', '/tmp'), `/home/u/.cache/${ID}/node-compile-cache`)
  assert.equal(cacheDirFor('linux', {}, '', '/tmp'), null)
  assert.equal(cacheDirFor('freebsd', {}, '', '/tmp'), null)
})

await check('the copies in sidecar-codex/ and sidecar-mcp/lib/ match this one', () => {
  const read = (p) => readFileSync(join(here, p), 'utf8').replaceAll('\r\n', '\n')
  const own = read('compile-cache.mjs')
  for (const copy of ['../sidecar-codex/compile-cache.mjs', '../sidecar-mcp/lib/compile-cache.mjs']) assert.equal(read(copy), own, copy)
})

// ── Part B: the real entry under the mock SDK ──────────────────────────────

/** How many distinct modules `source` imports by relative path. */
const localImports = (source) => new Set([...source.matchAll(/\bfrom '(\.\.?\/[^']+)'/g)].map((m) => m[1])).size

/** Cache files under `dir`, recursively; none when it does not exist. */
function cacheFilesUnder(dir) {
  if (!existsSync(dir)) return []
  return readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile() && join(e.parentPath ?? e.path, e.name).includes('node-compile-cache'))
}

/** Start index.mjs with home and temp dirs under `root`, close input once ready; resolve with stdout. */
function runSidecar(root) {
  return new Promise((resolve, reject) => {
    const home = join(root, 'home')
    const tmp = join(root, 'tmp')
    mkdirSync(home)
    mkdirSync(tmp)
    const env = {
      ...process.env, HOME: home, USERPROFILE: home, XDG_CACHE_HOME: join(home, '.xdg'), LOCALAPPDATA: join(home, 'AppData', 'Local'),
      TMPDIR: tmp, TEMP: tmp, TMP: tmp, MOCK_SCENARIO: 'permission',
    }
    // Either would turn the cache on before the entry runs and hide what it does.
    delete env.NODE_COMPILE_CACHE
    delete env.NODE_DISABLE_COMPILE_CACHE
    const child = spawn(
      process.execPath,
      // A URL: `--import` reads a Windows path (C:\...) as a URL with scheme `c:`.
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    const timer = setTimeout(() => { child.kill('SIGKILL'); reject(new Error(`no exit within 10 s; stdout: ${out.slice(0, 200)}`)) }, 10_000)
    let out = ''
    child.stdout.on('data', (d) => {
      out += d
      if (out.includes('"_puppeteer_ready"')) child.stdin.end()
    })
    child.on('error', reject)
    child.on('exit', () => { clearTimeout(timer); resolve(out) })
  })
}

await check('index.mjs: NDJSON only on stdout, modules cached in the user cache folder', async () => {
  const root = mkdtempSync(join(tmpdir(), 'sidecar-compile-cache-'))
  try {
    const out = await runSidecar(root)
    assert.ok(out.startsWith('{'), `stdout starts with ${JSON.stringify(out.slice(0, 20))}`)
    const lines = out.split('\n').filter((l) => l.trim()).map((l) => JSON.parse(l))
    assert.ok(lines.some((m) => m.type === '_puppeteer_ready'), 'no ready line')
    if (typeof nodeModule.enableCompileCache !== 'function') {
      console.log('skip cache check: this Node has no enableCompileCache')
      return
    }
    // The entry and the helper compile before the cache is on; main.mjs and
    // every module it imports after it, so each of them must be in the cache.
    const cached = cacheFilesUnder(join(root, 'home')).length
    const floor = 1 + localImports(readFileSync(join(here, 'main.mjs'), 'utf8'))
    assert.ok(cached >= floor, `${cached} files in the user cache folder, want main.mjs + its ${floor - 1} local imports`)
    assert.equal(cacheFilesUnder(join(root, 'tmp')).length, 0, 'cache files in the temp dir')
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
