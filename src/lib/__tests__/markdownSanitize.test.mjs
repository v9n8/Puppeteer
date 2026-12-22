// Raw HTML in a previewed .md file must not restyle the app: <style>, <link>
// and style="" are stripped, and class="" survives only for the mermaid
// placeholder names. See lib/markdownSanitize.ts.
// Run: node --test src/lib/__tests__/markdownSanitize.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import MarkdownIt from 'markdown-it'
import { PREVIEW_CLASS_ALLOW, PREVIEW_PURIFY_CONFIG, applyTableAlign, dropPreviewClassAttr } from '../markdownSanitize.ts'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

// The DOMPurify hook only sees (node, event); fake both, as node has no DOM.
function keeps(nodeName, attrName, attrValue) {
  const data = { attrName, attrValue, keepAttr: true, allowedAttributes: {}, forceKeepAttr: undefined }
  dropPreviewClassAttr({ nodeName }, data)
  return data.keepAttr
}

test('the preview config forbids style sheets and inline styles', () => {
  assert.ok(PREVIEW_PURIFY_CONFIG.FORBID_TAGS.includes('style'))
  assert.ok(PREVIEW_PURIFY_CONFIG.FORBID_TAGS.includes('link'))
  assert.ok(PREVIEW_PURIFY_CONFIG.FORBID_ATTR.includes('style'))
  // A blanket class ban would also strip the mermaid placeholder classes.
  assert.ok(!PREVIEW_PURIFY_CONFIG.FORBID_ATTR.includes('class'))
  assert.deepEqual(PREVIEW_PURIFY_CONFIG.USE_PROFILES, { html: true, svg: true, svgFilters: true })
  assert.ok(Object.isFrozen(PREVIEW_PURIFY_CONFIG))
})

test('the class hook drops every class except the mermaid placeholders', () => {
  assert.equal(keeps('DIV', 'class', 'hidden'), false)
  assert.equal(keeps('P', 'class', 'fixed inset-0'), false)
  assert.equal(keeps('DIV', 'class', 'mermaid-diagram evil'), false)
  assert.equal(keeps('rect', 'class', 'x'), false)
  assert.equal(keeps('DIV', 'CLASS', 'hidden'), false)
  assert.equal(keeps('DIV', 'class', ''), false)
})

test('the class hook keeps mermaid classes and other attributes', () => {
  for (const name of PREVIEW_CLASS_ALLOW) assert.equal(keeps('DIV', 'class', name), true)
  assert.equal(keeps('PRE', 'class', 'mermaid-src'), true)
  assert.equal(keeps('DIV', 'class', ' mermaid-render '), true)
  assert.equal(keeps('A', 'href', 'https://example.com/'), true)
  assert.equal(keeps('H2', 'id', 'title'), true)
  assert.equal(keeps('DIV', 'data-mermaid', 'graph TD'), true)
  assert.equal(keeps('svg', 'viewBox', '0 0 10 10'), true)
})

test('the mermaid fence emits only allowed class names', () => {
  const src = read('../mermaid.ts')
  for (const name of ['mermaid-diagram', 'mermaid-render', 'mermaid-src']) {
    assert.ok(src.includes(name))
    assert.ok(PREVIEW_CLASS_ALLOW.includes(name))
  }
})

test('the file viewer sanitizes with the preview config and class hook', () => {
  const viewer = read('../../components/fileViewer/renderers/MarkdownRenderer.vue')
  assert.match(viewer, /addHook\('uponSanitizeAttribute', dropPreviewClassAttr\)/)
  assert.match(viewer, /purify\.sanitize\(html, PREVIEW_PURIFY_CONFIG\)/)
})

function renderAligned(src) {
  const md = new MarkdownIt({ html: true })
  applyTableAlign(md)
  return md.render(src)
}

test('table column alignment survives as the align attribute, not style', () => {
  const html = renderAligned('| a | b | c | d |\n|:--|:-:|--:|---|\n| 1 | 2 | 3 | 4 |\n')
  for (const align of ['left', 'center', 'right']) {
    assert.equal(html.split(`<th align="${align}">`).length - 1, 1, align)
    assert.equal(html.split(`<td align="${align}">`).length - 1, 1, align)
  }
  assert.match(html, /<th>d<\/th>/)
  assert.ok(!html.includes('style='))
})

test('a table cell style other than a plain alignment is dropped whole', () => {
  const md = new MarkdownIt()
  md.core.ruler.push('evil', (state) => {
    for (const t of state.tokens) if (t.type === 'td_open') t.attrSet('style', 'text-align:right;color:red')
  })
  applyTableAlign(md)
  const html = md.render('| a |\n|---|\n| 1 |\n')
  assert.match(html, /<td>1<\/td>/)
  assert.ok(!html.includes('style=') && !html.includes('align='))
})

test('the file preview applies table alignment and still forbids style', () => {
  const src = read('../../components/fileViewer/renderers/MarkdownRenderer.vue')
  assert.match(src, /applyTableAlign\(_md\)/)
  assert.ok(PREVIEW_PURIFY_CONFIG.FORBID_ATTR.includes('style'))
})
