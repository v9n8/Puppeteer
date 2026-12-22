// Runs the "Write latest.json" step of release.yml on fixture .sig files and checks the
// manifest it writes, with and without `puppeteer_notes`, and with one macOS archive per
// architecture (assets-per-arch/) in place of the universal one.
// Run: node --test src/lib/__tests__/releaseManifest.test.mjs
//
// expected-latest-before.json is that step's output before notes existed, so it proves the
// old manifest keeps every key and value (the file is byte-identical when there are no notes).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = fileURLToPath(new URL('../../../', import.meta.url))
const FIXTURE = join(ROOT, 'src/lib/__tests__/fixtures/release-manifest')
const GOLDEN = readFileSync(join(FIXTURE, 'expected-latest-before.json'), 'utf8')

// The shell text of the step, de-indented, so the test runs what the workflow runs.
function writeLatestStep() {
  const lines = readFileSync(join(ROOT, '.github/workflows/release.yml'), 'utf8').split('\n')
  const start = lines.findIndex((l) => l.includes('- name: Write latest.json'))
  assert.ok(start >= 0, 'release.yml has a "Write latest.json" step')
  const runAt = lines.findIndex((l, i) => i > start && /^\s+run: \|\s*$/.test(l))
  assert.ok(runAt > start, 'the step has a `run: |` block')
  const indent = lines[runAt].match(/^\s*/)[0].length
  const body = []
  for (let i = runAt + 1; i < lines.length && (lines[i] === '' || lines[i].match(/^\s*/)[0].length > indent); i++) {
    body.push(lines[i].slice(indent + 2))
  }
  return body.join('\n')
}

// `notes`: undefined = no file, a string = the file's raw text. `sets`: fixture dirs merged into
// assets/; `drop`: file names removed from it afterwards.
function runIn({ notes, sets = ['assets'], drop = [] } = {}) {
  assert.equal(spawnSync('jq', ['--version']).status, 0, 'jq must be installed: the step needs it, so the test cannot skip')
  const dir = mkdtempSync(join(tmpdir(), 'manifest-'))
  for (const set of sets) cpSync(join(FIXTURE, set), join(dir, 'assets'), { recursive: true })
  for (const name of drop) rmSync(join(dir, 'assets', name))
  if (notes !== undefined) {
    mkdirSync(join(dir, 'update-notes'))
    writeFileSync(join(dir, 'update-notes/update-notes.json'), notes)
  }
  const res = spawnSync('bash', ['-c', writeLatestStep()], {
    cwd: dir,
    env: { ...process.env, PATH: `${join(FIXTURE, 'bin')}:${process.env.PATH}`, TAG: 'v2.3.0', REPO: 'owner/puppeteer' },
    encoding: 'utf8',
  })
  assert.equal(res.status, 0, res.stderr)
  return { out: readFileSync(join(dir, 'assets/latest.json'), 'utf8'), stdout: res.stdout }
}

const runStep = (notes) => runIn({ notes }).out

const NOTES = { date: '2026-12-13', items: [{ kind: 'fixed', en: 'Fix', vi: 'Sửa' }] }

test('no notes file: latest.json is byte-identical to the one before this change', () => {
  assert.equal(runStep(undefined), GOLDEN)
})

test('null, empty or non-object notes leave the manifest untouched', () => {
  for (const raw of ['null', '', '[1]', '"text"', '{broken']) {
    assert.equal(runStep(raw), GOLDEN, JSON.stringify(raw))
  }
})

test('notes are added as puppeteer_notes and nothing else changes', () => {
  const out = runStep(JSON.stringify(NOTES))
  const after = JSON.parse(out)
  assert.deepEqual(after.puppeteer_notes, NOTES)
  const rest = { ...after }
  delete rest.puppeteer_notes
  assert.deepEqual(rest, JSON.parse(GOLDEN))
  // version, pub_date and platforms print exactly as before: the golden minus its closing brace is a prefix.
  assert.ok(out.startsWith(GOLDEN.slice(0, GOLDEN.lastIndexOf('\n}'))))
})

test('key list is the old keys plus puppeteer_notes, never the plugin\'s notes key', () => {
  const keys = Object.keys(JSON.parse(runStep(JSON.stringify(NOTES))))
  assert.deepEqual(keys, [...Object.keys(JSON.parse(GOLDEN)), 'puppeteer_notes'])
  assert.ok(!keys.includes('notes'))
})

test('every platform keeps its key, url and signature with notes present', () => {
  const before = JSON.parse(GOLDEN).platforms
  const after = JSON.parse(runStep(JSON.stringify(NOTES))).platforms
  assert.equal(Object.keys(before).length, 8)
  assert.deepEqual(after, before)
  for (const [key, p] of Object.entries(after)) assert.ok(p.url && p.signature, key)
})

const PER_ARCH = { sets: ['assets', 'assets-per-arch'], drop: ['Puppeteer.app.tar.gz.sig'] }
const URL_BASE = 'https://github.com/owner/puppeteer/releases/download/v2.3.0/'
const sigOf = (name) => readFileSync(join(FIXTURE, 'assets-per-arch', name), 'utf8').replace(/\s/g, '')

test('per-arch macOS archives: each darwin key points at its own archive and signature', () => {
  const p = JSON.parse(runIn(PER_ARCH).out).platforms
  assert.deepEqual(p['darwin-aarch64'], {
    signature: sigOf('Puppeteer_aarch64.app.tar.gz.sig'),
    url: `${URL_BASE}Puppeteer_aarch64.app.tar.gz`,
  })
  assert.deepEqual(p['darwin-x86_64'], {
    signature: sigOf('Puppeteer_x64.app.tar.gz.sig'),
    url: `${URL_BASE}Puppeteer_x64.app.tar.gz`,
  })
})

test('per-arch macOS archives leave every Windows and Linux key as in the golden', () => {
  const golden = JSON.parse(GOLDEN).platforms
  const p = JSON.parse(runIn(PER_ARCH).out).platforms
  assert.deepEqual(Object.keys(p).sort(), Object.keys(golden).sort())
  const others = ['windows-x86_64', 'windows-x86_64-nsis', 'windows-x86_64-msi', 'linux-x86_64', 'linux-x86_64-appimage', 'linux-x86_64-deb']
  for (const key of others) assert.deepEqual(p[key], golden[key], key)
})

test('only the arm archive: warns that darwin-x86_64 is missing and still writes the manifest', () => {
  const { out, stdout } = runIn({ ...PER_ARCH, drop: [...PER_ARCH.drop, 'Puppeteer_x64.app.tar.gz.sig'] })
  assert.match(stdout, /::warning::latest\.json has no darwin-x86_64 entry/)
  const p = JSON.parse(out).platforms
  assert.ok(p['darwin-aarch64'])
  assert.equal(p['darwin-x86_64'], undefined)
})

test('the universal-era fixture warns about nothing', () => {
  assert.doesNotMatch(runIn().stdout, /::warning::/)
})
