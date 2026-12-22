// Unit tests for scripts/check-file-growth.mjs (files over 48 000 B must not keep growing).
// Run: node --test src/lib/__tests__/checkFileGrowth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { verdict, inScope, isLocaleJson, measureFrom, SHIM_MAX, storedSize } from '../../../scripts/check-file-growth.mjs'

const SCRIPT = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..', 'scripts', 'check-file-growth.mjs')

const blocked = (before, after) => verdict({ before, after }).blocked

test('a file that stays under the cap passes, however much it grows', () => {
  assert.equal(blocked(10_000, 30_000), false)
  assert.equal(blocked(0, 48_000), false)
})

test('a file crossing the cap for the first time is blocked when it grows more than 256 B', () => {
  assert.equal(blocked(47_000, 49_000), true)
  assert.equal(blocked(0, 60_000), true)
  assert.equal(blocked(48_000, 48_257), true)
  assert.equal(blocked(47_900, 48_150), false)
})

test('a file already over the cap may grow by bridging lines (200 B)', () => {
  assert.equal(blocked(100_000, 100_200), false)
  assert.equal(blocked(100_000, 100_256), false)
})

test('a file already over the cap is blocked when it grows 300 B', () => {
  assert.equal(blocked(100_000, 100_300), true)
  assert.equal(blocked(100_000, 100_257), true)
})

test('a file over the cap that shrinks passes', () => {
  assert.equal(blocked(100_000, 90_000), false)
  assert.equal(blocked(100_000, 47_000), false)
})

test('size on disk counts CRLF as LF, so a Windows checkout measures like the stored blob', () => {
  const lf = 'fn line() {}\n'.repeat(7_300)
  const crlf = lf.replaceAll('\n', '\r\n')
  const before = Buffer.byteLength(lf)
  assert.equal(storedSize(Buffer.from(lf)), before)
  assert.equal(storedSize(Buffer.from(crlf)), before)
  // A 17 B bridging line on a CRLF checkout is +17 B, not +17 B plus one byte per line.
  const bridged = Buffer.from(crlf + 'mod bridge_x;   \r\n')
  assert.equal(storedSize(bridged) - before, 17)
  assert.equal(blocked(before, storedSize(bridged)), false)
  // A lone CR is content, not a line ending.
  assert.equal(storedSize(Buffer.from('a\rb\r\n')), 4)
})

test('scope: source trees, extensions and locale json only', () => {
  assert.equal(inScope('src/components/StreamLog.vue'), true)
  assert.equal(inScope('src-tauri/src/commands/runs.rs'), true)
  assert.equal(inScope('sidecar-mcp/lib/schedule-tools.mjs'), true)
  assert.equal(inScope('relay/src/main.rs'), true)
  assert.equal(inScope('scripts/check-file-growth.mjs'), true)
  assert.equal(inScope('src/i18n/locales/en/settings.json'), true)
  assert.equal(inScope('src/i18n/locales/vi/accountLogin.json'), true)
  assert.equal(inScope('src-tauri/migrations/0001_init.sql'), false)
  assert.equal(inScope('src-tauri/build.rs'), false)
  assert.equal(inScope('docs/reports/plan.md'), false)
  assert.equal(inScope('landing/index.js'), false)
  assert.equal(inScope('pnpm-lock.yaml'), false)
  assert.equal(inScope('sidecar/node_modules/x/index.js'), false)
})

test('scope: other json stays out (lockfiles, fixtures, vectors, release notes, config)', () => {
  assert.equal(inScope('sidecar/package-lock.json'), false)
  assert.equal(inScope('pnpm-lock.yaml'), false)
  assert.equal(inScope('sidecar-codex/fixtures/x.methods.json'), false)
  assert.equal(inScope('remote-e2e/vectors/x.json'), false)
  assert.equal(inScope('src-tauri/src/focus/source_vectors.json'), false)
  assert.equal(inScope('src/lib/releases.json'), false)
  assert.equal(inScope('src-tauri/tauri.conf.json'), false)
  assert.equal(inScope('package.json'), false)
  assert.equal(inScope('scripts/i18n-glossary.json'), false)
  assert.equal(inScope('src/i18n/glossary.json'), false)
})

test('isLocaleJson: only json under src/i18n/locales', () => {
  assert.equal(isLocaleJson('src/i18n/locales/en/run.json'), true)
  assert.equal(isLocaleJson('src/i18n/index.ts'), false)
  assert.equal(isLocaleJson('src/i18n/locales/en/README.md'), false)
})

test('locale json is judged like source: grandfathered vi/settings.json (48 022 B)', () => {
  assert.equal(blocked(48_022, 48_200), false)
  assert.equal(blocked(48_022, 47_000), false)
  assert.equal(blocked(48_022, 48_300), true)
  assert.equal(blocked(0, 48_001), true)
  assert.equal(blocked(30_000, 47_999), false)
  assert.equal(blocked(47_700, 48_100), true)
})

// ── The CLI on a throwaway git repo ────────────────────────────────────────

/** `n` distinct source lines, so git can tell files apart and find copies. */
const lines = (tag, n) => Array.from({ length: n }, (_, i) => `export const ${tag}${i} = ${i}\n`).join('')
const BIG = lines('v', 3_000) // ~70 KB, over the cap
const SHIM = "// entry kept by name; the code moved to main.mjs\nawait import('./main.mjs')\n"

/**
 * Commit `before`, then `after` (path → content, null deletes), and run the
 * gate against the first commit. Resolves to its exit status and stderr.
 */
function runGate(before, after, config = {}) {
  const root = mkdtempSync(join(tmpdir(), 'file-growth-'))
  const git = (...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false', ...args], { cwd: root, stdio: 'pipe' })
  const write = (files) => {
    for (const [path, content] of Object.entries(files)) {
      if (content === null) rmSync(join(root, path))
      else {
        mkdirSync(dirname(join(root, path)), { recursive: true })
        writeFileSync(join(root, path), content)
      }
    }
    git('add', '-A')
    git('commit', '-q', '-m', 'x')
  }
  try {
    git('init', '-q', '-b', 'work')
    for (const [k, v] of Object.entries(config)) git('config', k, v)
    write(before)
    const base = git('rev-parse', 'HEAD').toString().trim()
    write(after)
    const r = spawnSync(process.execPath, [SCRIPT], { cwd: root, env: { ...process.env, BASE_SHA: base, GITHUB_ACTIONS: '' }, encoding: 'utf8' })
    return { status: r.status, stderr: r.stderr }
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
}

test('cli: a big file moved to a new name behind a small shim is measured against its old size', () => {
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': SHIM, 'sidecar-x/main.mjs': BIG + 'export const bridge = 1\n' })
  assert.equal(r.status, 0, r.stderr)
})

test('cli: the moved file is still judged on its own growth', () => {
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': SHIM, 'sidecar-x/main.mjs': BIG + lines('w', 40) })
  assert.equal(r.status, 1)
  assert.match(r.stderr, /sidecar-x\/main\.mjs: \d+ B → \d+ B/)
})

test('cli: a big new file is still blocked', () => {
  const r = runGate({ 'sidecar-x/index.mjs': SHIM }, { 'sidecar-x/big.mjs': lines('n', 3_000) })
  assert.equal(r.status, 1)
  assert.match(r.stderr, /sidecar-x\/big\.mjs: 0 B →/)
})

test('cli: a copy of a big file whose source stays is blocked like a new file', () => {
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': BIG + 'export const touched = 1\n', 'sidecar-x/copy.mjs': BIG })
  assert.equal(r.status, 1)
  assert.match(r.stderr, /sidecar-x\/copy\.mjs: 0 B →/)
})

test('cli: a plain rename is measured against the old name', () => {
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': null, 'sidecar-x/main.mjs': BIG })
  assert.equal(r.status, 0, r.stderr)
})

/** A shim of exactly `bytes` B: SHIM padded with one comment line. */
const shimOf = (bytes) => SHIM + '//' + 'x'.repeat(bytes - SHIM.length - 3) + '\n'

/** The paths the gate blocked, from its stderr. */
const blockedPaths = (stderr) => [...stderr.matchAll(/^  (\S+): \d+ B →/gm)].map((m) => m[1])

test('cli: two copies of one shimmed source: only the first keeps its old size', () => {
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': SHIM, 'sidecar-x/main.mjs': BIG, 'sidecar-x/main2.mjs': BIG })
  assert.equal(r.status, 1)
  assert.deepEqual(blockedPaths(r.stderr), ['sidecar-x/main2.mjs'])
  assert.match(r.stderr, /old size counts for its closest copy only/)
})

test('cli: a deleted source copied twice: the rename keeps its old size, the copy is new code', () => {
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': null, 'sidecar-x/a.mjs': BIG, 'sidecar-x/b.mjs': BIG })
  assert.equal(r.status, 1)
  assert.equal(blockedPaths(r.stderr).length, 1, r.stderr)
})

test('cli: a shim of exactly 1 024 B still counts as a move', () => {
  assert.equal(Buffer.byteLength(shimOf(1_024)), 1_024)
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': shimOf(1_024), 'sidecar-x/main.mjs': BIG })
  assert.equal(r.status, 0, r.stderr)
})

test('cli: a source of 1 025 B is no shim: the copy is new code, and the gate says why', () => {
  assert.equal(Buffer.byteLength(shimOf(1_025)), 1_025)
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': shimOf(1_025), 'sidecar-x/main.mjs': BIG })
  assert.equal(r.status, 1)
  assert.deepEqual(blockedPaths(r.stderr), ['sidecar-x/main.mjs'])
  assert.match(r.stderr, /copy of sidecar-x\/index\.mjs, which is gone or was not cut down to a shim \(≤ 1024 B\)/)
})

test('cli: moves are still found when the range is past git\'s rename limit', () => {
  // diff.renameLimit=1 stands in for a range of thousands of files: two
  // sources by two inexact targets is past it, and without -l0 git skips
  // inexact detection, so both moved files would read as new.
  const r = runGate(
    { 'sidecar-x/index.mjs': BIG, 'sidecar-x/other.mjs': lines('w', 3_000) },
    {
      'sidecar-x/index.mjs': SHIM, 'sidecar-x/main.mjs': BIG + 'export const bridge = 1\n',
      'sidecar-x/other.mjs': null, 'sidecar-x/other2.mjs': lines('w', 3_000) + 'export const touched = 1\n',
    },
    { 'diff.renameLimit': '1' },
  )
  assert.equal(r.status, 0, r.stderr)
})

test('measureFrom: a rename keeps its old path; one shimmed source backs only its first copy', () => {
  const sizes = { 'x/shim.mjs': 400, 'x/kept.mjs': 70_000 }
  const sizeNow = (p) => sizes[p] ?? null
  const got = measureFrom([
    { path: 'x/m.mjs', oldPath: 'x/old.mjs', copied: false },
    { path: 'x/a.mjs', oldPath: 'x/shim.mjs', copied: true },
    { path: 'x/b.mjs', oldPath: 'x/shim.mjs', copied: true },
    { path: 'x/c.mjs', oldPath: 'x/kept.mjs', copied: true },
    { path: 'x/d.mjs', oldPath: 'x/gone.mjs', copied: true },
    { path: 'x/new.mjs', oldPath: null },
  ], sizeNow)
  assert.deepEqual(got.map((f) => f.from), ['x/old.mjs', 'x/shim.mjs', null, null, null, null])
  assert.match(got[2].why, /another copy of x\/shim\.mjs/)
  assert.match(got[3].why, /copy of x\/kept\.mjs, which is gone or was not cut down/)
  assert.match(got[4].why, /copy of x\/gone\.mjs/)
  assert.equal(got[5].why, undefined)
})

test('measureFrom: SHIM_MAX is the largest shim', () => {
  assert.equal(SHIM_MAX, 1_024)
  const copyFrom = (size) => measureFrom([{ path: 'x/m.mjs', oldPath: 'x/i.mjs', copied: true }], () => size)[0].from
  assert.equal(copyFrom(1_024), 'x/i.mjs')
  assert.equal(copyFrom(1_025), null)
  assert.equal(copyFrom(0), 'x/i.mjs')
})

test('cli: which split part keeps the old size does not depend on file names', () => {
  // The shim's body split in two: the bigger part (over the cap) is the closer
  // copy, so it keeps the old size whatever the smaller part is called.
  const body = lines('v', 3_000).split('\n').slice(0, 3_000)
  const small = body.slice(0, 1_550).join('\n') + '\n'
  const large = body.slice(-1_550).join('\n') + '\n' + lines('w', 600)
  for (const name of ['a.mjs', 'c.mjs']) {
    const r = runGate({ 'sidecar-x/index.mjs': BIG }, { 'sidecar-x/index.mjs': SHIM, [`sidecar-x/${name}`]: small, 'sidecar-x/b.mjs': large })
    assert.equal(r.status, 0, `${name}: ${r.stderr}`)
  }
})

test('measureFrom: the source goes to its best copy (git score, then size, then path)', () => {
  const sizes = { 'x/i.mjs': 400, 'x/a.mjs': 39_000, 'x/b.mjs': 54_000, 'x/c.mjs': 54_000 }
  const sizeNow = (p) => sizes[p] ?? null
  const from = (files) => measureFrom(files, sizeNow).map((f) => f.from)
  const copy = (path, score) => ({ path, oldPath: 'x/i.mjs', copied: true, score })
  assert.deepEqual(from([copy('x/a.mjs', 50), copy('x/b.mjs', 53)]), [null, 'x/i.mjs'])
  assert.deepEqual(from([copy('x/a.mjs', 66), copy('x/b.mjs', 53)]), ['x/i.mjs', null])
  assert.deepEqual(from([copy('x/b.mjs', 53), copy('x/a.mjs', 50)]), ['x/i.mjs', null])
  assert.deepEqual(from([copy('x/a.mjs', 60), copy('x/b.mjs', 60)]), [null, 'x/i.mjs'])
  assert.deepEqual(from([copy('x/c.mjs', 60), copy('x/b.mjs', 60)]), [null, 'x/i.mjs'])
})

test('cli: the closest copy keeps the old size even when another copy is bigger', () => {
  // z.mjs holds two thirds of the body (git score ~66), b.mjs half of it plus
  // new code (score ~53, but bigger): z.mjs is the move, b.mjs is new code.
  const body = lines('v', 3_000).split('\n').slice(0, 3_000)
  const r = runGate({ 'sidecar-x/index.mjs': BIG }, {
    'sidecar-x/index.mjs': SHIM,
    'sidecar-x/z.mjs': body.slice(0, 2_000).join('\n') + '\n',
    'sidecar-x/b.mjs': body.slice(-1_600).join('\n') + '\n' + lines('w', 900),
  })
  assert.equal(r.status, 1)
  assert.deepEqual(blockedPaths(r.stderr), ['sidecar-x/b.mjs'])
})
