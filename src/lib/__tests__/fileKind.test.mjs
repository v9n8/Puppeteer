// lib/fileKind.ts: how the file viewer classifies a path and which renderer
// shows it, plus the fallback chain a failing renderer walks. The extension
// lists are written out here (not imported) so a list edit has to be deliberate.
// Run: node --test src/lib/__tests__/fileKind.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  classify, textFlavor, opensInPreview, primaryRenderer, rendererFor, nextRenderer, resolveRenderer, RENDERER_IDS, LARGE_TEXT_MAX_BYTES,
  QUICKLOOK_EXT, QUICKLOOK_FEATURE, quickLookOn, quickLookPx, SQLITE_EXT,
} from '../fileKind.ts'

const IMAGE = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif', 'apng']
const VIDEO = ['mp4', 'webm', 'mov', 'm4v', 'ogv', 'mkv']
const AUDIO = ['mp3', 'wav', 'ogg', 'oga', 'flac', 'm4a', 'aac']
const OTHER = [
  'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'pages', 'numbers', 'key',
  'zip', 'tar', 'gz', 'tgz', 'bz2', 'xz', 'rar', '7z',
  'exe', 'dmg', 'pkg', 'app', 'msi', 'deb', 'bin', 'so', 'dylib', 'dll', 'o', 'a', 'class', 'jar', 'wasm',
  'ttf', 'otf', 'woff', 'woff2', 'eot', 'psd', 'ai', 'sketch', 'fig', 'xcf', 'heic', 'tiff', 'tif', 'raw',
  'db', 'sqlite', 'sqlite3',
]

test('classify: every extension of the four lists, and pdf', () => {
  for (const [kind, list] of [['image', IMAGE], ['video', VIDEO], ['audio', AUDIO], ['other', OTHER], ['pdf', ['pdf']]]) {
    for (const ext of list) {
      assert.equal(classify(`dir/file.${ext}`), kind, ext)
      assert.equal(classify(`FILE.${ext.toUpperCase()}`), kind, `${ext} upper case`)
    }
  }
})

test('classify: anything else is text — no extension, unknown ones, dotted folders, dotfiles', () => {
  for (const path of ['Makefile', 'src/a.ts', 'README.md', 'dir.v2/readme', 'a.png/notes', '.env.example', 'data.csv', 'page.html', 'x.svgz', '']) {
    assert.equal(classify(path), 'text', path)
  }
  assert.equal(classify('A.PNG'), 'image')
  assert.equal(classify('archive.tar.gz'), 'other')
  assert.equal(classify('dir.v2/photo.jpeg'), 'image')
})

test('textFlavor / opensInPreview follow the viewer\'s file-name rules', () => {
  const flavors = {
    'a.md': 'markdown', 'a.MARKDOWN': 'markdown', 'a.mdx': 'markdown',
    'a.html': 'html', 'a.HTM': 'html', 'a.xhtml': 'html',
    'a.csv': 'csv', 'a.TSV': 'csv',
    'a.ts': null, 'md': null, 'a.md.txt': null, 'a.json': null,
  }
  for (const [path, flavor] of Object.entries(flavors)) {
    assert.equal(textFlavor(path), flavor, path)
    assert.equal(opensInPreview(path), flavor !== null, path)
  }
})

test('primaryRenderer: one renderer per kind', () => {
  assert.deepEqual(
    ['text', 'image', 'video', 'audio', 'pdf', 'other'].map(primaryRenderer),
    ['code', 'image', 'video', 'audio', 'pdf', 'fallback'],
  )
})

const GIB = 2 ** 30
const state = (over) => ({ kind: 'text', path: 'a.ts', mode: 'code', truncated: false, size: 10, editing: false, quickLook: false, sqliteMagic: false, ...over })

test('rendererFor: the viewer\'s branch order', () => {
  const cases = [
    [{ kind: 'image', path: 'a.png' }, 'image'],
    [{ kind: 'video', path: 'a.mp4' }, 'video'],
    [{ kind: 'audio', path: 'a.mp3' }, 'audio'],
    [{ kind: 'pdf', path: 'a.pdf' }, 'pdf'],
    [{ kind: 'other', path: 'a.zip' }, 'fallback'],
    // Media kinds win over everything a text file could be.
    [{ kind: 'image', path: 'a.png', truncated: true, editing: true, mode: 'preview' }, 'image'],
    [{ path: 'a.html', mode: 'preview' }, 'html'],
    // An HTML preview renders the file from disk, so it shows even when the text was too large.
    [{ path: 'a.html', mode: 'preview', truncated: true }, 'html'],
    [{ path: 'a.html', mode: 'preview', truncated: true, size: 3 * 1024 * 1024 }, 'html'],
    // Past the 2 MiB read: paged (large text) up to 1 GiB, the "too large" screen past it.
    [{ path: 'a.html', mode: 'code', truncated: true, size: GIB + 1 }, 'too-large'],
    [{ path: 'a.ts', truncated: true, size: GIB + 1 }, 'too-large'],
    [{ path: 'a.md', mode: 'preview', truncated: true, size: GIB + 1 }, 'too-large'],
    [{ path: 'a.log', truncated: true, size: 3 * 1024 * 1024 }, 'large-text'],
    [{ path: 'a.log', truncated: true, size: GIB }, 'large-text'],
    [{ path: 'a.md', mode: 'preview', truncated: true, size: 300 * 1024 * 1024 }, 'large-text'],
    [{ path: 'a.html', mode: 'code', truncated: true, size: 5 * 1024 * 1024 }, 'large-text'],
    [{ path: 'a.md', editing: true }, 'code'],
    [{ path: 'a.csv', mode: 'preview', editing: true }, 'code'],
    [{ path: 'a.csv', mode: 'preview' }, 'csv'],
    [{ path: 'a.tsv', mode: 'preview' }, 'csv'],
    [{ path: 'a.md', mode: 'preview' }, 'markdown'],
    [{ path: 'a.md', mode: 'code' }, 'code'],
    [{ path: 'a.html', mode: 'code' }, 'code'],
    [{ path: 'a.ts', mode: 'preview' }, 'code'],
    [{ path: 'a.ts' }, 'code'],
  ]
  for (const [over, id] of cases) assert.equal(rendererFor(state(over)), id, JSON.stringify(over))
})

test('nextRenderer: rendered views fall back to the source, everything else to the fallback screen', () => {
  const chain = Object.fromEntries(RENDERER_IDS.map((id) => [id, nextRenderer(id)]))
  assert.deepEqual(chain, {
    code: 'fallback', markdown: 'code', html: 'code', csv: 'code',
    image: 'fallback', video: 'fallback', audio: 'fallback', pdf: 'fallback',
    fallback: null, 'too-large': 'fallback', 'large-text': 'too-large', quicklook: 'fallback', sqlite: 'fallback',
  })
  assert.deepEqual([...RENDERER_IDS].sort(), ['audio', 'code', 'csv', 'fallback', 'html', 'image', 'large-text', 'markdown', 'pdf', 'quicklook', 'sqlite', 'too-large', 'video'])
  assert.equal(LARGE_TEXT_MAX_BYTES, GIB)
})

test('resolveRenderer: walks the chain past failed ids; null when nothing is left', () => {
  assert.equal(resolveRenderer('markdown', new Set()), 'markdown')
  assert.equal(resolveRenderer('markdown', new Set(['markdown'])), 'code')
  assert.equal(resolveRenderer('markdown', new Set(['markdown', 'code'])), 'fallback')
  assert.equal(resolveRenderer('markdown', new Set(['markdown', 'code', 'fallback'])), null)
  assert.equal(resolveRenderer('pdf', new Set(['pdf'])), 'fallback')
  assert.equal(resolveRenderer('code', new Set(['markdown'])), 'code', 'an unrelated failure does not move it')
})

// Quick Look (macOS qlmanage): office, iWork and image formats the viewer cannot draw.
const QUICKLOOK = ['doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'pages', 'numbers', 'key', 'heic', 'tiff', 'tif', 'psd', 'ai', 'sketch']

test('QUICKLOOK_EXT: the Quick Look list, all of them "other" files', () => {
  assert.deepEqual(QUICKLOOK_EXT, QUICKLOOK)
  for (const ext of QUICKLOOK) assert.equal(classify(`dir/f.${ext}`), 'other', ext)
  assert.equal(QUICKLOOK_FEATURE, 'files.quicklook')
})

test('rendererFor: Quick Look files on macOS with the switch on', () => {
  for (const ext of QUICKLOOK) {
    assert.equal(rendererFor(state({ kind: 'other', path: `d/f.${ext}`, quickLook: true })), 'quicklook', ext)
    assert.equal(rendererFor(state({ kind: 'other', path: `d/F.${ext.toUpperCase()}`, quickLook: true })), 'quicklook', `${ext} upper case`)
    assert.equal(rendererFor(state({ kind: 'other', path: `d/f.${ext}`, quickLook: false })), 'fallback', `${ext} off`)
  }
})

test('rendererFor: archives and binaries stay on the fallback screen', () => {
  for (const ext of ['zip', 'tar', 'gz', '7z', 'exe', 'dmg', 'bin', 'dll', 'jar', 'ttf', 'woff2', 'fig', 'xcf', 'raw']) {
    assert.equal(rendererFor(state({ kind: 'other', path: `a.${ext}`, quickLook: true })), 'fallback', ext)
  }
  // Only `other` files: text, images and PDFs keep their own renderers.
  assert.equal(rendererFor(state({ path: 'a.ts', quickLook: true })), 'code')
  assert.equal(rendererFor(state({ kind: 'image', path: 'a.png', quickLook: true })), 'image')
  assert.equal(rendererFor(state({ kind: 'pdf', path: 'a.pdf', quickLook: true })), 'pdf')
})

test('quickLookOn: macOS only, switch on only', () => {
  const cases = [['macos', true, true], ['macos', false, false], ['windows', true, false], ['windows', false, false], ['linux', true, false], ['linux', false, false]]
  for (const [os, on, want] of cases) assert.equal(quickLookOn(os, on), want, `${os} ${on}`)
})

test('quickLookPx: three buckets', () => {
  assert.equal(quickLookPx(0, 1), 512)
  assert.equal(quickLookPx(512, 1), 512)
  assert.equal(quickLookPx(513, 1), 1024)
  assert.equal(quickLookPx(800, 2), 2048)
  assert.equal(quickLookPx(1024, 1), 1024)
  assert.equal(quickLookPx(3000, 2), 2048)
})

test('classify: SQLite extensions are other files (no text read, no disk watch)', () => {
  assert.deepEqual(SQLITE_EXT, ['db', 'sqlite', 'sqlite3'])
  for (const path of ['a.db', 'B.SQLite', 'dir/c.sqlite3', 'C:\\Users\\me\\data.DB']) assert.equal(classify(path), 'other', path)
  assert.equal(classify('a.db-wal'), 'text', 'side files are not databases')
})

test('rendererFor: SQLite files and magic-detected files', () => {
  for (const path of ['a.db', 'd/B.SQLITE', 'c.sqlite3']) {
    assert.equal(rendererFor(state({ kind: 'other', path })), 'sqlite', path)
    assert.equal(rendererFor(state({ kind: 'other', path, quickLook: true })), 'sqlite', `${path} on macOS`)
  }
  // No extension (or another one): the shell found the header after the text read failed.
  assert.equal(rendererFor(state({ kind: 'other', path: 'x.bin', sqliteMagic: true })), 'sqlite')
  assert.equal(rendererFor(state({ kind: 'other', path: 'data', sqliteMagic: true })), 'sqlite')
  assert.equal(rendererFor(state({ kind: 'other', path: 'x.bin' })), 'fallback')
  // Quick Look keeps its files; other kinds keep their renderers.
  assert.equal(rendererFor(state({ kind: 'other', path: 'a.docx', quickLook: true, sqliteMagic: true })), 'quicklook')
  assert.equal(rendererFor(state({ kind: 'other', path: 'a.zip' })), 'fallback')
  assert.equal(rendererFor(state({ path: 'a.ts', sqliteMagic: true })), 'code')
  assert.equal(nextRenderer('sqlite'), 'fallback')
})
