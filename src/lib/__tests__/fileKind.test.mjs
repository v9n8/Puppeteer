// lib/fileKind.ts: how the file viewer classifies a path and which renderer
// shows it, plus the fallback chain a failing renderer walks. The extension
// lists are written out here (not imported) so a list edit has to be deliberate.
// Run: node --test src/lib/__tests__/fileKind.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  classify, textFlavor, opensInPreview, primaryRenderer, rendererFor, nextRenderer, resolveRenderer, RENDERER_IDS, LARGE_TEXT_MAX_BYTES,
} from '../fileKind.ts'

const IMAGE = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif', 'apng']
const VIDEO = ['mp4', 'webm', 'mov', 'm4v', 'ogv', 'mkv']
const AUDIO = ['mp3', 'wav', 'ogg', 'oga', 'flac', 'm4a', 'aac']
const OTHER = [
  'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'pages', 'numbers', 'key',
  'zip', 'tar', 'gz', 'tgz', 'bz2', 'xz', 'rar', '7z',
  'exe', 'dmg', 'pkg', 'app', 'msi', 'deb', 'bin', 'so', 'dylib', 'dll', 'o', 'a', 'class', 'jar', 'wasm',
  'ttf', 'otf', 'woff', 'woff2', 'eot', 'psd', 'ai', 'sketch', 'fig', 'xcf', 'heic', 'tiff', 'tif', 'raw',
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
const state = (over) => ({ kind: 'text', path: 'a.ts', mode: 'code', truncated: false, size: 10, editing: false, ...over })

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
    fallback: null, 'too-large': 'fallback', 'large-text': 'too-large',
  })
  assert.deepEqual([...RENDERER_IDS].sort(), ['audio', 'code', 'csv', 'fallback', 'html', 'image', 'large-text', 'markdown', 'pdf', 'too-large', 'video'])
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
