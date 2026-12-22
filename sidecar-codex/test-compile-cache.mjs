// Node's compile cache for the Codex sidecar: index.mjs turns it on before it
// imports main.mjs. Runs the real entry against the fixture app-server with
// home and temp dirs in a fresh folder: the cache must hold the sidecar's
// modules (so it was on before they compiled), in the home side, and stdout
// must carry only NDJSON. compile-cache.mjs itself is tested, and checked to
// match this folder's copy, in sidecar/test-compile-cache.mjs.
//
// Run: node test-compile-cache.mjs   (from the sidecar-codex/ dir)
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs'
import * as nodeModule from 'node:module'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))

/** Cache files under `dir`, recursively; none when it does not exist. */
function cacheFilesUnder(dir) {
  if (!existsSync(dir)) return []
  return readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile() && join(e.parentPath ?? e.path, e.name).includes('node-compile-cache'))
}

const root = mkdtempSync(join(tmpdir(), 'puppeteer-codex-compile-cache-'))
const home = join(root, 'home')
const tmp = join(root, 'tmp')
const work = join(root, 'work')
for (const d of [home, tmp, work]) mkdirSync(d)

const env = {
  ...process.env, HOME: home, USERPROFILE: home, XDG_CACHE_HOME: join(home, '.xdg'), LOCALAPPDATA: join(home, 'AppData', 'Local'),
  TMPDIR: tmp, TEMP: tmp, TMP: tmp, PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
}
// Either would turn the cache on before the entry runs and hide what it does.
delete env.NODE_COMPILE_CACHE
delete env.NODE_DISABLE_COMPILE_CACHE
delete env.PUPPETEER_RESUME_SESSION

const { out, code } = await new Promise((resolve) => {
  const child = spawn(process.execPath, [join(here, 'index.mjs')], { cwd: work, stdio: ['pipe', 'pipe', 'inherit'], env })
  const timer = setTimeout(() => { child.kill('SIGKILL'); resolve({ out, code: 'timeout' }) }, 15_000)
  let out = ''
  child.stdout.on('data', (d) => {
    out += d
    if (out.includes('"_puppeteer_ready"')) child.stdin.end()
  })
  child.on('exit', (code) => { clearTimeout(timer); resolve({ out, code }) })
})

const checks = {}
const lines = out.split('\n').filter((l) => l.trim())
checks.stdoutStartsWithJson = out.startsWith('{')
checks.stdoutOnlyNdjson = lines.every((l) => { try { JSON.parse(l); return true } catch { return false } })
checks.ready = lines.some((l) => l.includes('"_puppeteer_ready"'))
checks.exitedOk = code === 0
let cached = null
if (typeof nodeModule.enableCompileCache === 'function') {
  // The entry and the helper compile before the cache is on; main.mjs and
  // every module it imports after it, so each of them must be in the cache.
  cached = cacheFilesUnder(home).length
  const main = readFileSync(join(here, 'main.mjs'), 'utf8')
  checks.cachedInHome = cached >= 1 + new Set([...main.matchAll(/\bfrom '(\.\.?\/[^']+)'/g)].map((m) => m[1])).size
  checks.nothingInTemp = cacheFilesUnder(tmp).length === 0
} else {
  console.log('skip cache check: this Node has no enableCompileCache')
}
rmSync(root, { recursive: true, force: true })

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, cached, code, pass }))
process.exit(pass ? 0 : 1)
