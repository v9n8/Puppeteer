// Unit tests for lib/gitPatch.ts (git sources of the Changed files tab: the
// unified-diff parser and find in diff). Run: node --test src/lib/__tests__/gitPatch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'

const { filterFiles, findHits, gitRequest, parsePatch, pickSha, statusKey, stepHit } = await import('../gitPatch.ts')

const lines = (...l) => l.join('\n') + '\n'

test('parsePatch: two hunks carry old / new line numbers', () => {
  const [f] = parsePatch(lines(
    'diff --git a/src/a.ts b/src/a.ts',
    'index 111..222 100644',
    '--- a/src/a.ts',
    '+++ b/src/a.ts',
    '@@ -1,3 +1,3 @@ function top()',
    ' one',
    '-two',
    '+2',
    ' three',
    '@@ -10,2 +10,3 @@',
    ' ten',
    '+ten and a half',
    ' eleven',
  ))
  assert.equal(f.path, 'src/a.ts')
  assert.equal(f.oldPath, null)
  assert.equal(f.hunks.length, 2)
  assert.equal(f.hunks[0].header, '@@ -1,3 +1,3 @@ function top()')
  assert.deepEqual(f.hunks[0].lines, [
    { kind: 'ctx', text: 'one', oldNo: 1, newNo: 1 },
    { kind: 'del', text: 'two', oldNo: 2 },
    { kind: 'add', text: '2', newNo: 2 },
    { kind: 'ctx', text: 'three', oldNo: 3, newNo: 3 },
  ])
  assert.deepEqual(f.hunks[1].lines.map((l) => [l.kind, l.oldNo, l.newNo]), [
    ['ctx', 10, 10], ['add', undefined, 11], ['ctx', 11, 12],
  ])
})

test('parsePatch: new file and deleted file', () => {
  const files = parsePatch(lines(
    'diff --git a/new.txt b/new.txt',
    'new file mode 100644',
    'index 000..abc',
    '--- /dev/null',
    '+++ b/new.txt',
    '@@ -0,0 +1,2 @@',
    '+x',
    '+y',
    'diff --git a/gone.txt b/gone.txt',
    'deleted file mode 100644',
    'index abc..000',
    '--- a/gone.txt',
    '+++ /dev/null',
    '@@ -1 +0,0 @@',
    '-bye',
  ))
  assert.equal(files.length, 2)
  assert.deepEqual([files[0].path, files[0].isNew, files[0].isDeleted], ['new.txt', true, false])
  assert.deepEqual(files[0].hunks[0].lines.map((l) => l.newNo), [1, 2])
  assert.deepEqual([files[1].path, files[1].isNew, files[1].isDeleted], ['gone.txt', false, true])
  assert.deepEqual(files[1].hunks[0].lines, [{ kind: 'del', text: 'bye', oldNo: 1 }])
})

test('parsePatch: rename without and with a content change', () => {
  const files = parsePatch(lines(
    'diff --git a/old.txt b/moved.txt',
    'similarity index 100%',
    'rename from old.txt',
    'rename to moved.txt',
    'diff --git a/a b/b',
    'similarity index 80%',
    'rename from a',
    'rename to b',
    'index 1..2 100644',
    '--- a/a',
    '+++ b/b',
    '@@ -1 +1 @@',
    '-x',
    '+y',
  ))
  assert.deepEqual([files[0].path, files[0].oldPath, files[0].isRename, files[0].hunks.length], ['moved.txt', 'old.txt', true, 0])
  assert.deepEqual([files[1].path, files[1].oldPath, files[1].isRename, files[1].hunks.length], ['b', 'a', true, 1])
})

test('parsePatch: binary file is flagged, with no hunks', () => {
  const files = parsePatch(lines(
    'diff --git a/img.png b/img.png',
    'new file mode 100644',
    'index 000..abc',
    'Binary files /dev/null and b/img.png differ',
    'diff --git a/x.bin b/x.bin',
    'index 1..2 100644',
    'GIT binary patch',
    'literal 3',
    'Kcmb=-0000',
  ))
  assert.deepEqual(files.map((f) => [f.path, f.binary, f.hunks.length]), [['img.png', true, 0], ['x.bin', true, 0]])
})

test('parsePatch: a CRLF line renders without its \\r', () => {
  const [f] = parsePatch('diff --git a/w.txt b/w.txt\r\n--- a/w.txt\r\n+++ b/w.txt\r\n@@ -1 +1 @@\r\n-old\r\n+new\r\n')
  assert.equal(f.path, 'w.txt')
  assert.deepEqual(f.hunks[0].lines.map((l) => l.text), ['old', 'new'])
})

test('parsePatch: "\\ No newline at end of file" is a note, not a line', () => {
  const [f] = parsePatch(lines(
    'diff --git a/n.txt b/n.txt',
    '--- a/n.txt',
    '+++ b/n.txt',
    '@@ -1 +1 @@',
    '-a',
    '\\ No newline at end of file',
    '+b',
    '\\ No newline at end of file',
  ))
  assert.deepEqual(f.hunks[0].lines.map((l) => [l.kind, l.oldNo, l.newNo]), [
    ['del', 1, undefined], ['note', undefined, undefined], ['add', undefined, 1], ['note', undefined, undefined],
  ])
})

test('parsePatch: quoted path with escapes, and a path with spaces', () => {
  const files = parsePatch(lines(
    'diff --git "a/tab\\there.txt" "b/tab\\there.txt"',
    '--- "a/tab\\there.txt"',
    '+++ "b/tab\\there.txt"',
    '@@ -1 +1 @@',
    '-a',
    '+b',
    'diff --git "a/caf\\303\\251.txt" "b/caf\\303\\251.txt"',
    'new file mode 100644',
    'Binary files /dev/null and "b/caf\\303\\251.txt" differ',
    'diff --git a/dir with space/héllo 日本.txt b/dir with space/héllo 日本.txt',
    'new file mode 100644',
    '--- /dev/null',
    // git ends a name holding a space with a tab
    '+++ b/dir with space/héllo 日本.txt\t',
    '@@ -0,0 +1 @@',
    '+x',
    'diff --git a/sp ace b/sp ace',
    'old mode 100644',
    'new mode 100755',
  ))
  assert.deepEqual(files.map((f) => f.path), ['tab\there.txt', 'café.txt', 'dir with space/héllo 日本.txt', 'sp ace'])
})

test('parsePatch: an empty patch has no file, a patch cut mid-file keeps what it has', () => {
  assert.deepEqual(parsePatch(''), [])
  const [f] = parsePatch(lines('diff --git a/a b/a', '--- a/a', '+++ b/a', '@@ -1,5 +1,5 @@', ' one'))
  assert.equal(f.hunks[0].lines.length, 1)
})

const listed = [
  { path: 'src/Foo.ts', old_path: null, status: 'modified', added: 2, deleted: 1 },
  { path: 'docs/readme.md', old_path: null, status: 'added', added: 3, deleted: 0 },
  { path: 'img.png', old_path: null, status: 'added', added: null, deleted: null },
]

test('filterFiles: case-insensitive path substring, or a file with a content hit; empty query keeps all', () => {
  assert.deepEqual(filterFiles(listed, 'foo').map((f) => f.path), ['src/Foo.ts'])
  assert.deepEqual(filterFiles(listed, 'FOO', new Set(['docs/readme.md'])).map((f) => f.path), ['src/Foo.ts', 'docs/readme.md'])
  assert.deepEqual(filterFiles(listed, '  ').map((f) => f.path), listed.map((f) => f.path))
})

test('findHits: matches in file-list order, then hunk / line order; stepHit wraps', () => {
  const patch = parsePatch(lines(
    'diff --git a/docs/readme.md b/docs/readme.md',
    '--- /dev/null',
    '+++ b/docs/readme.md',
    '@@ -0,0 +1,3 @@',
    '+FOO here',
    '+nothing',
    '+foo again',
    'diff --git a/src/Foo.ts b/src/Foo.ts',
    '--- a/src/Foo.ts',
    '+++ b/src/Foo.ts',
    '@@ -1,2 +1,2 @@',
    ' const x = 1',
    '-old foo',
    '+new',
  ))
  const parsed = new Map(patch.map((f) => [f.path, f]))
  const hits = findHits(listed, parsed, 'Foo')
  // File-list order: src/Foo.ts is listed before docs/readme.md.
  assert.deepEqual(hits, [
    { path: 'src/Foo.ts', hunk: 0, line: 1 },
    { path: 'docs/readme.md', hunk: 0, line: 0 },
    { path: 'docs/readme.md', hunk: 0, line: 2 },
  ])
  assert.deepEqual(findHits(listed, parsed, ''), [])
  assert.equal(stepHit(2, 3, 1), 0)
  assert.equal(stepHit(0, 3, -1), 2)
  assert.equal(stepHit(-1, 3, 1), 0)
  assert.equal(stepHit(0, 0, 1), -1)
})

test('statusKey: binary wins over the status', () => {
  assert.equal(statusKey(listed[0]), 'run.changedFiles.statusModified')
  assert.equal(statusKey(listed[2]), 'run.changedFiles.binary')
  assert.equal(statusKey({ ...listed[0], status: 'type_changed' }), 'run.changedFiles.statusTypeChanged')
})

test('gitRequest: the chosen base wins over the default; no base or no commit means no request', () => {
  assert.equal(gitRequest('session', null, 'main', null), null)
  assert.deepEqual(gitRequest('uncommitted', null, null, null), { kind: 'uncommitted' })
  assert.deepEqual(gitRequest('branch', null, 'origin/main', null), { kind: 'branch', base: 'origin/main' })
  assert.deepEqual(gitRequest('branch', 'dev', 'origin/main', null), { kind: 'branch', base: 'dev' })
  assert.equal(gitRequest('branch', null, null, null), null)
  assert.equal(gitRequest('commit', null, null, null), null)
  assert.deepEqual(gitRequest('commit', null, null, 'abc'), { kind: 'commit', sha: 'abc' })
})

test('pickSha: a reloaded list keeps the chosen commit while listed, else shows the newest', () => {
  const c = (sha) => ({ sha, short: sha, author: 'a', time: 0, subject: 's' })
  assert.equal(pickSha([c('new'), c('old')], 'old'), 'old')
  assert.equal(pickSha([c('new'), c('old')], null), 'new')
  assert.equal(pickSha([c('new')], 'gone'), 'new')
  assert.equal(pickSha([], 'gone'), null)
})
