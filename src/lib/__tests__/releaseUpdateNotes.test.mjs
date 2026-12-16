// Unit tests for scripts/release-update-notes.mjs (the `puppeteer_notes` of latest.json).
// Run: node --test src/lib/__tests__/releaseUpdateNotes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { NOTES_LIMITS, notesForVersion } from '../../../scripts/release-update-notes.mjs'

const SCRIPT = fileURLToPath(new URL('../../../scripts/release-update-notes.mjs', import.meta.url))
const item = (over = {}) => ({ kind: 'added', en: 'English', vi: 'Tiếng Việt', ...over })
const entry = (over = {}) => ({ version: '1.2.3', date: '2026-12-13', items: [item()], ...over })

test('a valid entry becomes { date, items } without the version', () => {
  assert.deepEqual(notesForVersion([entry()], '1.2.3'), { date: '2026-12-13', items: [item()] })
})

test('the entry is found by exact version, not by position', () => {
  const releases = [entry({ version: '1.2.4', items: [item({ en: 'newer' })] }), entry()]
  assert.equal(notesForVersion(releases, '1.2.3').items[0].en, 'English')
  assert.throws(() => notesForVersion([entry({ version: '1.2.30' })], '1.2.3'), /no entry/)
})

test('a missing entry or a non-list file throws', () => {
  assert.throws(() => notesForVersion([entry()], '9.9.9'), /no entry/)
  assert.throws(() => notesForVersion({ version: '1.2.3' }, '1.2.3'), /not a list/)
})

test('extra item keys are dropped and text is trimmed', () => {
  const notes = notesForVersion([entry({ items: [item({ en: '  hi  ', extra: 1 })] })], '1.2.3')
  assert.deepEqual(notes.items[0], { kind: 'added', en: 'hi', vi: 'Tiếng Việt' })
})

test('an unknown kind, a bad date or an empty list is refused', () => {
  assert.throws(() => notesForVersion([entry({ items: [item({ kind: 'removed' })] })], '1.2.3'), /unknown kind/)
  assert.throws(() => notesForVersion([entry({ date: '13/12/2026' })], '1.2.3'), /date/)
  assert.throws(() => notesForVersion([entry({ items: [] })], '1.2.3'), /items/)
  assert.throws(() => notesForVersion([entry({ items: undefined })], '1.2.3'), /items/)
})

test('item count, text length and serialized size are capped', () => {
  const many = (n) => Array.from({ length: n }, () => item())
  assert.equal(notesForVersion([entry({ items: many(NOTES_LIMITS.maxItems) })], '1.2.3').items.length, 50)
  assert.throws(() => notesForVersion([entry({ items: many(51) })], '1.2.3'), /items/)
  assert.equal(notesForVersion([entry({ items: [item({ en: 'é'.repeat(500) })] })], '1.2.3').items[0].en.length, 500)
  assert.throws(() => notesForVersion([entry({ items: [item({ en: 'x'.repeat(501) })] })], '1.2.3'), /en must be/)
  assert.throws(() => notesForVersion([entry({ items: [item({ vi: '   ' })] })], '1.2.3'), /vi must be/)
  assert.throws(() => notesForVersion([entry({ items: [item({ en: undefined })] })], '1.2.3'), /en must be/)
  // 50 items x 2 x 500 three-byte characters is far over 64 KiB even though every cap above holds.
  const fat = many(50).map(() => item({ en: '日'.repeat(500), vi: '日'.repeat(500) }))
  assert.throws(() => notesForVersion([entry({ items: fat })], '1.2.3'), /bytes/)
})

test('the real releases.json has a valid entry for its newest version', () => {
  const releases = JSON.parse(readFileSync(new URL('../releases.json', import.meta.url), 'utf8'))
  assert.ok(notesForVersion(releases, releases[0].version).items.length > 0)
})

const run = (releases, tag) => {
  const dir = mkdtempSync(join(tmpdir(), 'notes-'))
  const input = join(dir, 'releases.json')
  const out = join(dir, 'out.json')
  writeFileSync(input, releases)
  const res = spawnSync('node', [SCRIPT, input, tag, out], { encoding: 'utf8' })
  return { res, out: () => readFileSync(out, 'utf8') }
}

test('CLI writes the notes object for a good tag', () => {
  const { res, out } = run(JSON.stringify([entry()]), 'v1.2.3')
  assert.equal(res.status, 0)
  assert.deepEqual(JSON.parse(out()), { date: '2026-12-13', items: [item()] })
})

test('CLI writes null with a warning and exits 0 on bad data', () => {
  for (const [name, raw, tag] of [
    ['malformed JSON', '{not json', 'v1.2.3'],
    ['no entry', JSON.stringify([entry()]), 'v9.9.9'],
    ['unknown kind', JSON.stringify([entry({ items: [item({ kind: 'x' })] })]), 'v1.2.3'],
  ]) {
    const { res, out } = run(raw, tag)
    assert.equal(res.status, 0, name)
    assert.equal(out(), 'null', name)
    assert.match(res.stdout, /^::warning::/, name)
  }
})

test('CLI exits 2 on the wrong argument count', () => {
  const res = spawnSync('node', [SCRIPT, 'only-one'], { encoding: 'utf8' })
  assert.equal(res.status, 2)
})
