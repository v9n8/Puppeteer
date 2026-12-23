// Unit tests for lib/fileLinks.ts: which text references in a session resolve
// to a project file, and the line they point at (UX-43); bare paths in prose and
// the batched existence check behind them (UX-44).
// Run: node --test src/lib/__tests__/fileLinks.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import MarkdownIt from 'markdown-it'
import {
  codePathCandidate, createPathChecker, findPlainPaths, hrefFileRef, isAbsolute, linkTargetPath, matchProjectFile,
  parseLineRef, splitLineRef,
} from '../fileLinks.ts'

const FILES = new Set(['src/a.ts', 'src/lib/b.ts', 'docs/README.md', 'README.md', 'x/dup.ts', 'y/dup.ts'])
const ROOT = '/Users/me/proj'
const match = (raw) => matchProjectFile(raw, FILES, ROOT)

test('matchProjectFile: plain, ./ and suffix paths', () => {
  assert.equal(match('src/a.ts'), 'src/a.ts')
  assert.equal(match('./src/a.ts'), 'src/a.ts')
  assert.equal(match('lib/b.ts'), 'src/lib/b.ts')
  assert.equal(match('b.ts'), 'src/lib/b.ts')
})

test('matchProjectFile: a line reference does not stop the match', () => {
  for (const raw of ['src/a.ts:12', 'src/a.ts:12:5', 'a.ts:12-20', 'src/a.ts#L12', 'src/a.ts#L12-L20', 'src/a.ts:12,']) {
    assert.equal(match(raw), 'src/a.ts', raw)
  }
})

test('matchProjectFile: an absolute path inside the project matches as relative', () => {
  assert.equal(match(`${ROOT}/src/a.ts`), 'src/a.ts')
  assert.equal(match(`${ROOT}/src/a.ts:12`), 'src/a.ts')
  assert.equal(matchProjectFile(`${ROOT}/src/a.ts`, FILES, `${ROOT}/`), 'src/a.ts')
})

test('matchProjectFile: absolute paths outside the project, ambiguous names and non-files do not match', () => {
  assert.equal(match('/Users/me/other/src/a.ts'), null)
  assert.equal(match(`${ROOT}-copy/src/a.ts`), null)
  assert.equal(matchProjectFile(`${ROOT}/src/a.ts`, FILES), null) // no root given
  assert.equal(match('dup.ts'), null)
  assert.equal(match('x/dup.ts'), 'x/dup.ts')
  assert.equal(match('missing.ts'), null)
  assert.equal(match('array.map'), null)
  assert.equal(match('src/a.ts and more'), null)
  assert.equal(match(''), null)
})

test('splitLineRef / parseLineRef: line, line:column, ranges and anchors', () => {
  assert.deepEqual(splitLineRef('a.ts:12'), { path: 'a.ts', line: 12 })
  assert.deepEqual(splitLineRef('a.ts:12:5'), { path: 'a.ts', line: 12 })
  assert.deepEqual(splitLineRef('a.ts:12-20'), { path: 'a.ts', line: 12 })
  assert.deepEqual(splitLineRef('a.ts#L12-L20'), { path: 'a.ts', line: 12 })
  assert.deepEqual(splitLineRef('a.ts#42'), { path: 'a.ts', line: 42 })
  assert.deepEqual(splitLineRef('/abs/a.ts'), { path: '/abs/a.ts', line: null })
  assert.equal(parseLineRef('src/a.ts:7:3`'), 7)
  assert.equal(parseLineRef('README.md#install'), null)
  assert.equal(parseLineRef('src/a.ts'), null)
})

test('hrefFileRef: markdown link targets', () => {
  assert.deepEqual(hrefFileRef('src/a.ts#L12'), { path: 'src/a.ts', line: 12 })
  assert.deepEqual(hrefFileRef('/abs/a.ts:12'), { path: '/abs/a.ts', line: 12 })
  assert.deepEqual(hrefFileRef('README.md#install'), { path: 'README.md', line: null })
  assert.deepEqual(hrefFileRef('/Users/v%C5%A9/a.ts'), { path: '/Users/vũ/a.ts', line: null })
  assert.deepEqual(hrefFileRef('a%E0.ts'), { path: 'a%E0.ts', line: null }) // malformed escape kept
  assert.deepEqual(hrefFileRef('C:/a.ts'), { path: 'C:/a.ts', line: null })
  assert.equal(hrefFileRef('#section'), null)
  assert.equal(hrefFileRef('https://example.com/a.ts'), null)
  assert.equal(hrefFileRef('vscode://file/a.ts'), null)
})

test('hrefFileRef: a # inside the path is part of it, only a trailing #fragment goes (RT-14)', () => {
  assert.deepEqual(hrefFileRef('tasks/#28/x.md'), { path: 'tasks/#28/x.md', line: null })
  assert.deepEqual(hrefFileRef('tasks/#28/x.md#L12'), { path: 'tasks/#28/x.md', line: 12 })
  assert.deepEqual(hrefFileRef('tasks/#28/x.md#usage'), { path: 'tasks/#28/x.md', line: null })
  assert.deepEqual(hrefFileRef('tasks/%2328/x.md'), { path: 'tasks/#28/x.md', line: null })
  assert.deepEqual(hrefFileRef('x.md#L12'), { path: 'x.md', line: 12 })
})

test('linkTargetPath: a relative link is read from the linking file\'s folder', () => {
  assert.equal(linkTargetPath('docs/eval/00-README.md', '01-track-a.md'), 'docs/eval/01-track-a.md')
  assert.equal(linkTargetPath('docs/eval/00-README.md', './sub/x.md'), 'docs/eval/sub/x.md')
  assert.equal(linkTargetPath('docs/eval/00-README.md', '../other.md'), 'docs/other.md')
  assert.equal(linkTargetPath('README.md', 'docs/a.md'), 'docs/a.md')
  assert.equal(linkTargetPath('README.md', '../up.md'), '../up.md')
  assert.equal(linkTargetPath('/Users/me/notes/a.md', '../b.md'), '/Users/me/b.md')
  assert.equal(linkTargetPath('/a.md', '../../b.md'), '/b.md')
  assert.equal(linkTargetPath('docs/a.md', '/abs/b.md'), '/abs/b.md')
  assert.equal(linkTargetPath('docs/a.md', 'C:/b.md'), 'C:/b.md')
})

// The session renderer turns off linkify's fuzzy matching: `.md` / `.rs` are
// country-code domains, so `README.md` became http://README.md and opened the browser.
test('session markdown: README.md stays text, URLs with a scheme still link', () => {
  const src = readFileSync(new URL('../markdown.ts', import.meta.url), 'utf8')
  assert.match(src, /_md\.linkify\.set\(\{ fuzzyLink: false \}\)/)
  const md = new MarkdownIt({ html: false, linkify: true, typographer: true, breaks: true })
  md.linkify.set({ fuzzyLink: false })
  const html = md.render('See README.md and main.rs, then https://example.com/x')
  assert.doesNotMatch(html, /http:\/\/README\.md|http:\/\/main\.rs/)
  assert.match(html, /<a href="https:\/\/example\.com\/x">/)
  assert.match(md.render('[a](/abs/a.ts:12)'), /<a href="\/abs\/a\.ts:12">/)
})

const found = (text) => findPlainPaths(text).map((p) => [p.text, p.path, p.line])

test('findPlainPaths: the forms a sentence names a file in', () => {
  assert.deepEqual(found('Xem README.md nhé.'), [['README.md', 'README.md', null]])
  assert.deepEqual(found('see src/a.ts:12, then a.ts:12-20.'), [['src/a.ts:12', 'src/a.ts', 12], ['a.ts:12-20', 'a.ts', 12]])
  assert.deepEqual(found('at src/a.ts:12:5 and src/b.ts#L3-L9'), [['src/a.ts:12:5', 'src/a.ts', 12], ['src/b.ts#L3-L9', 'src/b.ts', 3]])
  assert.deepEqual(found('wrote /tmp/out/plan.md'), [['/tmp/out/plan.md', '/tmp/out/plan.md', null]])
  assert.deepEqual(found('[a](src/a.ts#L12)'), [['src/a.ts#L12', 'src/a.ts', 12]])
  assert.deepEqual(found('(./src/a.ts) and ../lib/x.vue'), [['./src/a.ts', './src/a.ts', null], ['../lib/x.vue', '../lib/x.vue', null]])
  assert.deepEqual(found('.github/workflows/ci.yml'), [['.github/workflows/ci.yml', '.github/workflows/ci.yml', null]])
  assert.deepEqual(found('ファイルsrc/a.tsを開く'), [['src/a.ts', 'src/a.ts', null]])
  assert.deepEqual(found('Path: src/a.ts: done'), [['src/a.ts', 'src/a.ts', null]])
  const [p] = findPlainPaths('in x/a.ts.')
  assert.equal('in x/a.ts.'.slice(p.start, p.end), 'x/a.ts')
})

test('findPlainPaths: what must not read as a path', () => {
  for (const text of [
    'array.map(fn)', 'version 1.2.3', 'e.g. this', 'https://example.com/a/b.ts', 'http://x.io/README.md',
    'www.example.com', 'foo.tsz', 'foo.ts-bar', '~/notes/a.md', 'just words', 'https://x.io/tasks/#1/a.md',
  ]) {
    assert.deepEqual(found(text), [], text)
  }
})

test('codePathCandidate: an inline-code path the project list may not know', () => {
  assert.equal(codePathCandidate('tasks/#27/po-comment-draft.md'), 'tasks/#27/po-comment-draft.md')
  assert.equal(codePathCandidate('dist/app.js:12'), 'dist/app.js')
  assert.equal(codePathCandidate('.env.local'), null) // `local` is not a file extension we link
  assert.equal(codePathCandidate('/Users/me/proj/out/a.ts#L3,'), '/Users/me/proj/out/a.ts')
  for (const raw of ['', 'pnpm build:vite', 'array.map', 'v1.2.3', 'x'.repeat(198) + '.ts']) {
    assert.equal(codePathCandidate(raw), null, raw)
  }
})

test('isAbsolute: a POSIX path or a Windows drive path', () => {
  for (const p of ['/a', 'C:\\a', 'c:/a']) assert.equal(isAbsolute(p), true, p)
  for (const p of ['a/b', './a', '~/a', 'C:a', '\\\\server\\share\\a', '']) assert.equal(isAbsolute(p), false, p)
})

test('findPlainPaths: Windows absolute paths', () => {
  assert.deepEqual(found('see C:\\repo\\src\\a.ts now'), [['C:\\repo\\src\\a.ts', 'C:\\repo\\src\\a.ts', null]])
  assert.deepEqual(found('see C:/repo/src/a.ts now'), [['C:/repo/src/a.ts', 'C:/repo/src/a.ts', null]])
  assert.deepEqual(found('c:\\x\\a.ts'), [['c:\\x\\a.ts', 'c:\\x\\a.ts', null]])
  for (const suffix of [':12', ':12:5', ':12-20', '#L12']) {
    assert.deepEqual(found(`at C:\\repo\\a.ts${suffix} ok`), [[`C:\\repo\\a.ts${suffix}`, 'C:\\repo\\a.ts', 12]], suffix)
  }
  for (const text of ['in C:\\a.ts.', '(C:\\a.ts)']) {
    const [p] = findPlainPaths(text)
    assert.equal(text.slice(p.start, p.end), 'C:\\a.ts', text)
  }
})

test('findPlainPaths: Windows forms that must not link', () => {
  for (const text of [
    'https://x/C:/a.ts', 'file:///C:/a.ts', '\\\\server\\share\\a.ts', '\\\\?\\C:\\a.ts', 'C:a.ts',
    'C:\\Program Files\\a.ts', 'xC:\\a.ts',
  ]) {
    assert.deepEqual(found(text), [], text)
  }
})

test('findPlainPaths: a `#` in a folder name is part of the path', () => {
  const abs = '/Users/WorkSpace/repos/Personal/Puppeteer/tasks/#UX-182/brief.md'
  const hits = findPlainPaths(abs)
  assert.equal(hits.length, 1)
  assert.deepEqual([hits[0].start, hits[0].text, hits[0].path, hits[0].line], [0, abs, abs, null])
  for (const text of [
    'tasks/#UX-182/brief.md', 'a#b/x.md', './tasks/#UX-182/x.md', '../tasks/#UX-182/x.md',
    'C:\\tasks\\#UX-182\\x.md', 'C:/tasks/#UX-182/x.md',
  ]) {
    assert.deepEqual(found(text), [[text, text, null]], text)
    assert.equal(findPlainPaths(text)[0].start, 0, text)
  }
  assert.deepEqual(found('xem tasks/#UX-182/prompt.md.'), [['tasks/#UX-182/prompt.md', 'tasks/#UX-182/prompt.md', null]])
  for (const text of ['tasks/#UX-182/a.ts:12', 'tasks/#UX-182/a.ts#L12']) {
    assert.deepEqual(found(text), [[text, 'tasks/#UX-182/a.ts', 12]], text)
  }
})

test('findPlainPaths: a line reference on the file name still reads as a line', () => {
  for (const text of ['src/a.ts#L12', 'src/a.ts#L12-L20', 'src/a.ts:12']) {
    assert.deepEqual(found(text), [[text, 'src/a.ts', 12]], text)
  }
})

test('matchProjectFile: a Windows root matches any case and either separator', () => {
  const win = (raw, root = 'C:\\repo') => matchProjectFile(raw, FILES, root)
  assert.equal(win('C:\\repo\\src\\a.ts'), 'src/a.ts')
  assert.equal(win('c:/REPO/src\\a.ts:12'), 'src/a.ts')
  assert.equal(win('C:\\repo\\src\\a.ts', 'C:/repo/'), 'src/a.ts')
  assert.equal(win('C:\\other\\src\\a.ts'), null)
  assert.equal(match('/users/me/proj/src/a.ts'), null) // a POSIX root stays case-sensitive
})

test('codePathCandidate: a Windows path in backticks', () => {
  assert.equal(codePathCandidate('C:\\repo\\a.ts:12'), 'C:\\repo\\a.ts')
})

test('FileViewer does not prefix the project to a Windows absolute path', () => {
  const src = readFileSync(new URL('../../components/FileViewer.vue', import.meta.url), 'utf8')
  assert.match(src, /import \{[^}]*\bisAbsolute\b[^}]*\} from '@\/lib\/fileLinks'/)
  assert.match(src, /const abs = isAbsolute\(path\) \?/)
  assert.doesNotMatch(src, /path\.startsWith\('\/'\) \? path :/)
})

test('createPathChecker: one batched call per tick, cached, split at the cap', async () => {
  const calls = []
  const checker = createPathChecker(async (paths) => {
    calls.push(paths)
    return paths.map((p) => p.startsWith('yes'))
  }, 2)
  assert.equal(checker.known('yes1'), undefined)
  await Promise.all([checker.check(['yes1', 'no1']), checker.check(['yes2', 'yes1'])])
  assert.deepEqual(calls, [['yes1', 'no1'], ['yes2']])
  assert.equal(checker.known('yes1'), true)
  assert.equal(checker.known('no1'), false)
  await checker.check(['yes1', 'no1', 'yes2'])
  assert.equal(calls.length, 2) // answered from the cache
})

test('createPathChecker: clear forgets answers and drops the ones in flight', async () => {
  let release
  const gate = new Promise((r) => { release = r })
  let n = 0
  const checker = createPathChecker(async (paths) => {
    n++
    if (n === 1) await gate
    return paths.map(() => true)
  })
  const first = checker.check(['a.ts'])
  await Promise.resolve()
  checker.clear()
  release()
  await first
  assert.equal(checker.known('a.ts'), undefined) // asked before the clear: dropped
  await checker.check(['a.ts'])
  assert.equal(checker.known('a.ts'), true)
  assert.equal(n, 2)
})

test('createPathChecker: a failed call caches nothing and rejects', async () => {
  let fail = true
  const checker = createPathChecker(async (paths) => {
    if (fail) throw new Error('down')
    return paths.map(() => true)
  })
  await assert.rejects(checker.check(['a.ts']))
  assert.equal(checker.known('a.ts'), undefined)
  fail = false
  await checker.check(['a.ts'])
  assert.equal(checker.known('a.ts'), true)
})

// FL-01: a code path the checker once called missing (a file the agent made in a
// worktree, copied into the project later) stayed text after the turn ended:
// clearing the answers did not re-render the entries already on screen.
test('clearing the path answers re-links the finalized log entries', () => {
  const src = readFileSync(new URL('../../components/sessions/useComposerMention.ts', import.meta.url), 'utf8')
  assert.doesNotMatch(src, /pathChecker\.clear\(\)(?![\s\S]{0,40}pathAnswersCleared\.value\+\+)/)
  assert.match(src, /fileListVersion = computed\(\(\) => projectFilesStore\.version\([^)]*\) \+ pathAnswersCleared\.value\)/)
  assert.match(src, /watch\(sessionRoot, forgetPathAnswers\)/)
  const log = readFileSync(new URL('../../components/StreamLog.vue', import.meta.url), 'utf8')
  // The entry memo (lib/streamEntryMemo) keys on it; streamEntryMemo.test.mjs checks the hit / miss.
  assert.match(log, /v-memo="streamEntryMemo\.entryMemo\(memoView, entry, i\)"/)
  assert.match(log, /fileListVersion: props\.fileListVersion/)
})

test('findPlainPaths: a long run of path segments stays fast (bounded repeat)', () => {
  // Unbounded segment repeats rescanned the whole run from every start (~2 s at 40 KB);
  // the generous bound leaves room for a loaded CI machine.
  for (const text of [
    'a/'.repeat(20000) + 'x',
    'C:\\' + 'a\\'.repeat(20000) + 'x',
    '../'.repeat(13000) + 'x',
    'A'.repeat(40000),
    'a-'.repeat(20000),
  ]) {
    const t0 = performance.now()
    findPlainPaths(text)
    assert.ok(performance.now() - t0 < 1000, 'findPlainPaths took too long')
  }
})

test('findPlainPaths: a path next to a long blob still links', () => {
  const [p] = findPlainPaths('see src/a.ts then ' + 'A'.repeat(5000) + ' and b/c.ts')
  assert.equal(p.text, 'src/a.ts')
  assert.equal(findPlainPaths('see src/a.ts then ' + 'A'.repeat(5000) + ' and b/c.ts').length, 2)
})

test('findPlainPaths: a path with 30 directories is still linked whole', () => {
  const path = 'd/'.repeat(30) + 'f.ts'
  assert.deepEqual(findPlainPaths(`see ${path} now`).map((m) => m.path), [path])
})

test('ImageCompareView and ItemBody treat a Windows drive path as absolute', () => {
  const img = readFileSync(new URL('../../components/ImageCompareView.vue', import.meta.url), 'utf8')
  assert.match(img, /import \{[^}]*\bisAbsolute\b[^}]*\} from '@\/lib\/fileLinks'/)
  assert.match(img, /isAbsolute\(rel\)/)
  assert.doesNotMatch(img, /startsWith\('\/'\)/)
  const item = readFileSync(new URL('../../components/items/ItemBody.vue', import.meta.url), 'utf8')
  assert.doesNotMatch(item, /startsWith\('\/'\)/)
})
