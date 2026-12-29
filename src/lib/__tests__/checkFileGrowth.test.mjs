// Unit tests for scripts/check-file-growth.mjs (files over 48 000 B must not keep growing).
// Run: node --test src/lib/__tests__/checkFileGrowth.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { verdict, inScope, isLocaleJson, measureFrom, SHIM_MAX, SIZE_CAP, storedSize, updateBaseline } from '../../../scripts/check-file-growth.mjs'

const REPO = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..')
const SCRIPT = join(REPO, 'scripts', 'check-file-growth.mjs')
const BASELINE_PATH = 'scripts/file-size-baseline.json'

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

const blockedAt = (before, after, baseline) => verdict({ before, after, baseline }).blocked

test('baseline: +60 B on a file already 240 B past its baseline is blocked', () => {
  assert.equal(blocked(100_240, 100_300), false) // the per-commit rule alone lets it through
  assert.equal(blockedAt(100_240, 100_300, 100_000), true)
  assert.equal(verdict({ before: 100_240, after: 100_300, baseline: 100_000 }).overBaseline, true)
})

test('baseline: baseline + 256 passes, + 257 is blocked, even when the step is small', () => {
  assert.equal(blockedAt(100_246, 100_256, 100_000), false)
  assert.equal(blockedAt(100_247, 100_257, 100_000), true)
  assert.equal(blockedAt(100_000, 100_256, 100_000), false)
})

test('baseline: shrinking below the baseline passes; no baseline is the old rule', () => {
  assert.equal(blockedAt(100_000, 99_000, 100_000), false)
  assert.equal(blockedAt(100_000, 47_000, 100_000), false)
  const cases = [[10_000, 30_000], [47_000, 49_000], [100_000, 100_200], [100_000, 100_300], [100_000, 90_000]]
  for (const [before, after] of cases) {
    assert.deepEqual(verdict({ before, after, baseline: undefined }), verdict({ before, after }))
  }
  assert.equal(verdict({ before: 100_000, after: 100_300 }).overBaseline, false)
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
 * gate (with `args`) against the first commit. Returns its exit status,
 * stderr, stdout and the baseline file's text after the run (null if absent).
 */
function runGate(before, after, config = {}, args = []) {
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
    const r = spawnSync(process.execPath, [SCRIPT, ...args], { cwd: root, env: { ...process.env, BASE_SHA: base, GITHUB_ACTIONS: '' }, encoding: 'utf8' })
    let baseline = null
    try {
      baseline = readFileSync(join(root, BASELINE_PATH), 'utf8')
    } catch (err) {
      if (err.code !== 'ENOENT') throw err
    }
    return { status: r.status, stderr: r.stderr, stdout: r.stdout, baseline }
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

// ── The fixed size baseline ───────────────────────────────────────────────

const BIG_SIZE = Buffer.byteLength(BIG)
/** Exactly `n` B of comment text (n ≥ 3). */
const pad = (n) => '//' + 'x'.repeat(n - 3) + '\n'
const baselineJson = (files) => JSON.stringify({ version: 1, files }, null, 2) + '\n'
const ENTRY = 'sidecar-x/index.mjs'

test('cli: small steps that add up past baseline + 256 B are blocked, and the old rule alone passes them', () => {
  // The base commit already holds the file 200 B past its baseline; +100 B more passes the per-commit rule.
  const before = { [ENTRY]: BIG + pad(200), [BASELINE_PATH]: baselineJson({ [ENTRY]: BIG_SIZE }) }
  const r = runGate(before, { [ENTRY]: BIG + pad(300) })
  assert.equal(r.status, 1)
  assert.match(r.stderr, new RegExp(`${ENTRY}: ${BIG_SIZE + 200} B → ${BIG_SIZE + 300} B`))
  assert.match(r.stderr, new RegExp(`baseline ${BIG_SIZE} B \\+ 256 B = ${BIG_SIZE + 256} B`))
  const control = runGate({ [ENTRY]: BIG + pad(200) }, { [ENTRY]: BIG + pad(300) })
  assert.equal(control.status, 0, control.stderr)
})

test('cli: a file that shrank but is still past baseline + 256 B shows a signed delta', () => {
  const before = { [ENTRY]: BIG + pad(1_300), [BASELINE_PATH]: baselineJson({ [ENTRY]: BIG_SIZE }) }
  const r = runGate(before, { [ENTRY]: BIG + pad(300) })
  assert.equal(r.status, 1)
  assert.match(r.stderr, /\(-1000 B\)/)
  assert.doesNotMatch(r.stderr, /\+-/)
})

test('cli: a file within baseline + 256 B passes', () => {
  const r = runGate({ [ENTRY]: BIG, [BASELINE_PATH]: baselineJson({ [ENTRY]: BIG_SIZE }) }, { [ENTRY]: BIG + pad(256) })
  assert.equal(r.status, 0, r.stderr)
})

test('cli: a renamed file whose baseline key was not moved is blocked; with the key moved it passes', () => {
  const before = { [ENTRY]: BIG, [BASELINE_PATH]: baselineJson({ [ENTRY]: BIG_SIZE }) }
  const stale = runGate(before, { [ENTRY]: null, 'sidecar-x/main.mjs': BIG })
  assert.equal(stale.status, 1)
  assert.match(stale.stderr, /baseline key of sidecar-x\/index\.mjs not moved to sidecar-x\/main\.mjs/)
  const moved = runGate(before, { [ENTRY]: null, 'sidecar-x/main.mjs': BIG, [BASELINE_PATH]: baselineJson({ 'sidecar-x/main.mjs': BIG_SIZE }) })
  assert.equal(moved.status, 0, moved.stderr)
})

test('cli: a renamed file that ends under the cap needs no baseline key', () => {
  const before = { [ENTRY]: BIG, [BASELINE_PATH]: baselineJson({ [ENTRY]: BIG_SIZE }) }
  const small = lines('v', 1_000)
  const r = runGate(before, { [ENTRY]: null, 'sidecar-x/main.mjs': small })
  assert.equal(r.status, 0, r.stderr)
})

test('cli: a stale baseline only prints a note, the gate stays green', () => {
  const baseline = baselineJson({ [ENTRY]: BIG_SIZE + 1_000, 'sidecar-x/gone.mjs': 60_000 })
  const r = runGate({ [ENTRY]: BIG, [BASELINE_PATH]: baseline }, { 'docs/x.md': 'x' })
  assert.equal(r.status, 0, r.stderr)
  assert.match(r.stdout, new RegExp(`baseline lists ${ENTRY} at ${BIG_SIZE + 1_000} B, now ${BIG_SIZE} B`))
  assert.match(r.stdout, /baseline lists sidecar-x\/gone\.mjs at 60000 B, now gone/)
  assert.match(r.stdout, /--update/)
})

test('cli: a baseline that cannot be read fails the gate instead of switching the cap off', () => {
  const r = runGate({ [ENTRY]: BIG, [BASELINE_PATH]: '{ "version": 2, "files": {} }\n' }, { [ENTRY]: BIG + pad(10) })
  assert.equal(r.status, 1)
  assert.match(r.stderr, /cannot read scripts\/file-size-baseline\.json/)
  const bad = runGate({ [ENTRY]: BIG, [BASELINE_PATH]: baselineJson({ [ENTRY]: -5 }) }, { 'docs/x.md': 'x' })
  assert.equal(bad.status, 1)
  assert.match(bad.stderr, /cannot read/)
})

test('updateBaseline: lowers, drops gone and under-cap keys, never raises, never adds', () => {
  const sizes = { 'a.rs': 70_000, 'b.rs': 60_000, 'c.rs': 40_000, 'd.rs': 90_000, 'new.rs': 80_000 }
  const old = { 'a.rs': 100_000, 'b.rs': 50_000, 'c.rs': 100_000, 'gone.rs': 100_000, 'd.rs': 90_000 }
  const { files, changes } = updateBaseline(old, Object.keys(sizes), (p) => sizes[p] ?? null)
  assert.deepEqual(files, { 'a.rs': 70_000, 'b.rs': 50_000, 'd.rs': 90_000 })
  assert.equal(changes.length, 3)
  assert.match(changes.join('\n'), /lowered a\.rs 100000 → 70000 B/)
  assert.match(changes.join('\n'), /removed c\.rs/)
  assert.match(changes.join('\n'), /removed gone\.rs/)
})

test('updateBaseline: with no baseline yet it takes every in-scope tracked file over the cap, sorted', () => {
  const sizes = { 'src-tauri/src/z.rs': 49_000, 'sidecar-x/a.mjs': SIZE_CAP + 1, 'src/small.ts': 100, 'docs/big.md': 90_000, 'src-tauri/build.rs': 90_000, 'src/exact.ts': SIZE_CAP }
  const { files, changes } = updateBaseline(null, Object.keys(sizes), (p) => sizes[p] ?? null)
  assert.deepEqual(Object.keys(files), ['sidecar-x/a.mjs', 'src-tauri/src/z.rs'])
  assert.deepEqual(files, { 'sidecar-x/a.mjs': SIZE_CAP + 1, 'src-tauri/src/z.rs': 49_000 })
  assert.equal(changes.length, 2)
  assert.match(changes.join('\n'), /added sidecar-x\/a\.mjs 48001 B/)
})

test('cli --update: lowers the stored size and writes the canonical file', () => {
  const r = runGate({ [ENTRY]: BIG, [BASELINE_PATH]: baselineJson({ [ENTRY]: BIG_SIZE + 500, 'sidecar-x/gone.mjs': 60_000 }) }, { 'docs/x.md': 'x' }, {}, ['--update'])
  assert.equal(r.status, 0, r.stderr)
  assert.equal(r.baseline, baselineJson({ [ENTRY]: BIG_SIZE }))
  assert.match(r.stdout, new RegExp(`lowered ${ENTRY} ${BIG_SIZE + 500} → ${BIG_SIZE} B`))
  assert.match(r.stdout, /removed sidecar-x\/gone\.mjs/)
})

test('cli --update: never raises a key, and an unchanged tree gives no diff', () => {
  const text = baselineJson({ [ENTRY]: BIG_SIZE - 300 })
  const r = runGate({ [ENTRY]: BIG, [BASELINE_PATH]: text }, { 'docs/x.md': 'x' }, {}, ['--update'])
  assert.equal(r.status, 0, r.stderr)
  assert.equal(r.baseline, text)
  assert.match(r.stdout, /baseline already up to date/)
})

test('cli --update: with no baseline file it creates one from the tracked files over the cap', () => {
  const r = runGate({ [ENTRY]: BIG, 'sidecar-x/small.mjs': SHIM, 'docs/big.md': BIG }, { 'docs/x.md': 'x' }, {}, ['--update'])
  assert.equal(r.status, 0, r.stderr)
  assert.equal(r.baseline, baselineJson({ [ENTRY]: BIG_SIZE }))
  assert.match(r.stdout, new RegExp(`added ${ENTRY} ${BIG_SIZE} B`))
})

test('the committed baseline file: canonical text, in-scope keys, sorted, all over the cap', () => {
  const text = readFileSync(join(REPO, BASELINE_PATH), 'utf8')
  const data = JSON.parse(text)
  assert.equal(data.version, 1)
  const keys = Object.keys(data.files)
  assert.deepEqual(keys, [...keys].sort())
  for (const key of keys) {
    assert.equal(inScope(key), true, key)
    assert.equal(Number.isInteger(data.files[key]) && data.files[key] > SIZE_CAP, true, key)
  }
  assert.equal(text, baselineJson(data.files))
})
