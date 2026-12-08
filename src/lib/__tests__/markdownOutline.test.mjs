// Unit tests for lib/markdownOutline.ts (viewer outline + compare kind).
// Run: node --test src/lib/__tests__/markdownOutline.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { compareKind, markdownOutline, outlineMaxHeight, revealScrollTop } from '../markdownOutline.ts'

test('lists ATX headings with level, text and slug', () => {
  const out = markdownOutline('# Title\n\ntext\n\n## Second part\n### Third\n')
  assert.deepEqual(out, [
    { level: 1, text: 'Title', slug: 'title' },
    { level: 2, text: 'Second part', slug: 'second-part' },
    { level: 3, text: 'Third', slug: 'third' },
  ])
})

test('ignores headings inside fenced code blocks', () => {
  const src = '# A\n```sh\n# not a heading\n```\n~~~\n## nor this\n~~~\n## B\n'
  assert.deepEqual(markdownOutline(src).map(i => i.text), ['A', 'B'])
})

test('a longer fence is not closed by a shorter one', () => {
  const src = '````\n```\n# inside\n````\n# out\n'
  assert.deepEqual(markdownOutline(src).map(i => i.text), ['out'])
})

test('duplicate headings get unique slugs', () => {
  const out = markdownOutline('# Notes\n## Notes\n## Notes\n')
  assert.deepEqual(out.map(i => i.slug), ['notes', 'notes-1', 'notes-2'])
})

test('strips inline markdown and closing hashes; keeps non-latin letters', () => {
  const out = markdownOutline('## `code` and [link](http://x.y) ##\n# Đăng nhập SSO\n')
  assert.equal(out[0].text, 'code and link')
  assert.equal(out[1].slug, 'đăng-nhập-sso')
})

test('requires a space after the hashes and skips empty headings', () => {
  assert.deepEqual(markdownOutline('#nospace\n#\n####### seven\n'), [])
})

test('compareKind: image, text and not comparable', () => {
  assert.equal(compareKind('a/b/logo.PNG'), 'image')
  assert.equal(compareKind('src/session.ts'), 'text')
  assert.equal(compareKind('README.md'), 'text')
  assert.equal(compareKind('Makefile'), 'text')
  assert.equal(compareKind('doc/spec.pdf'), null)
  assert.equal(compareKind('clip.mp4'), null)
  assert.equal(compareKind('build/app.exe'), null)
})

test('outline max height follows the pane height, whole pixels only', () => {
  assert.equal(outlineMaxHeight(600), 600)
  assert.equal(outlineMaxHeight(600.7), 600)
})

test('outline max height stays unset while the pane has no usable height', () => {
  for (const h of [0, -5, NaN, Infinity]) assert.equal(outlineMaxHeight(h), null)
})

test('an item inside the outline view needs no scrolling', () => {
  assert.equal(revealScrollTop(100, 28, 80, 300), null)
})

test('an item above the outline view scrolls to its top', () => {
  assert.equal(revealScrollTop(40, 28, 100, 300), 40)
})

test('an item below the outline view scrolls to its bottom edge', () => {
  assert.equal(revealScrollTop(400, 28, 50, 300), 128)
})

test('an item taller than the outline view aligns to its top', () => {
  assert.equal(revealScrollTop(400, 500, 0, 300), 400)
})

const vue = readFileSync(new URL('../../components/files/MarkdownOutline.vue', import.meta.url), 'utf8')
const script = vue.slice(0, vue.indexOf('</script>'))
const style = vue.slice(vue.indexOf('<style'))

test('outline panel is capped by the pane, not by the window, and keeps wheel scrolling to itself', () => {
  assert.ok(!/100vh/.test(vue))
  assert.match(style, /overscroll-behavior:\s*contain/)
})

test('outline panel observes the scroll pane and releases the observer', () => {
  const watcher = script.slice(script.indexOf('() => props.scrollEl'), script.indexOf('onBeforeUnmount(() =>'))
  assert.match(watcher, /new ResizeObserver\(/)
  assert.match(watcher, /\.observe\(el\)/)
  assert.match(watcher, /disconnect\(\)/)
  const unmount = script.slice(script.indexOf('onBeforeUnmount(() =>'))
  assert.match(unmount, /resize\?\.disconnect\(\)/)
})

test('outline panel never scrolls the document to reveal the active item', () => {
  const calls = script.match(/scrollIntoView\(/g) ?? []
  assert.equal(calls.length, 1)
  assert.ok(script.slice(script.indexOf('function go(')).includes('scrollIntoView('))
})
