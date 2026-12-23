// The app's only iframe (components/SandboxedHtmlFrame.vue) shows pages from disk
// over asset://: the file viewer's HTML preview and an answer's rendered ```html
// block. The asset scope covers every project folder, so with `allow-same-origin`
// the page would share the asset origin and its scripts could fetch() any file in
// them (a key or token kept in a repo) and post it out. Pinned so the flag cannot
// come back quietly, nor a second iframe with its own flags appear.
// The page (agent-written, or from a cloned repo) must not open windows either: without
// `allow-popups` the engine refuses them in the frame; the native layer only denies them
// today because no new-window handler is set, which a later change could quietly undo.
// `srcdoc` and frames built in code are out: they would bypass this one tag.
// Run: node --test src/lib/__tests__/htmlPreviewSandbox.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'

const src = new URL('../../', import.meta.url)
const files = readdirSync(src, { recursive: true })
  .map((f) => f.split('\\').join('/'))
  .filter((f) => /\.(vue|ts)$/.test(f) && !f.includes('__tests__'))
  .map((f) => ({ path: f, code: readFileSync(new URL(f, src), 'utf8') }))
const FRAME = 'components/SandboxedHtmlFrame.vue'
const frame = () => files.find((f) => f.path === FRAME)?.code ?? ''

function iframes() {
  return files.flatMap((f) => (f.code.match(/<iframe\b[^>]*>/g) ?? []).map((tag) => ({ path: f.path, tag })))
}

function sandbox(tag) {
  const m = tag.match(/\ssandbox="([^"]*)"/)
  assert.ok(m, `iframe without a static sandbox attribute: ${tag}`)
  return m[1].split(/\s+/).filter(Boolean)
}

test('the app has exactly one iframe, in the shared sandboxed frame', () => {
  assert.deepEqual(iframes().map((i) => i.path), [FRAME])
})

test('its sandbox is exactly scripts, forms and modals: an opaque origin that still runs its scripts', () => {
  const [{ tag }] = iframes()
  assert.deepEqual(sandbox(tag).sort(), ['allow-forms', 'allow-modals', 'allow-scripts'])
})

test('it cannot share the origin, open windows, download or navigate the app', () => {
  const banned = [
    'allow-same-origin',
    'allow-downloads',
    'allow-popups',
    'allow-popups-to-escape-sandbox',
    'allow-top-navigation',
    'allow-top-navigation-by-user-activation',
    'allow-top-navigation-to-custom-protocols',
  ]
  for (const { tag } of iframes()) {
    const flags = sandbox(tag)
    for (const flag of banned) assert.ok(!flags.includes(flag), `sandbox has ${flag}: ${flags.join(' ')}`)
  }
})

test('no caller can change the flags or load a page another way', () => {
  // Attributes a caller passes are not forwarded onto the iframe.
  assert.match(frame(), /defineOptions\(\{ inheritAttrs: false \}\)/)
  for (const { path, code } of files) {
    assert.ok(!/srcdoc/i.test(code), `srcdoc in ${path}`)
    assert.ok(!/createElement\(\s*['"]iframe['"]/i.test(code), `iframe built in code in ${path}`)
    // h('iframe'), createVNode('iframe'), <component is="iframe">: a frame
    // outside the shared tag, whose flags this file would never see.
    if (path !== FRAME) assert.ok(!/['"`]iframe['"`]/i.test(code), `iframe named in code in ${path}`)
    assert.ok(!/(:|v-bind:)sandbox\b/.test(code), `bound sandbox in ${path}`)
  }
})

test('the file viewer and the answer preview both use the shared frame, passing no flags', () => {
  for (const path of ['components/fileViewer/renderers/HtmlRenderer.vue', 'components/inlineHtml/InlineHtmlPreview.vue']) {
    const code = files.find((f) => f.path === path)?.code ?? ''
    const uses = code.match(/<SandboxedHtmlFrame\b[^>]*>/g) ?? []
    assert.equal(uses.length, 1, path)
    assert.ok(!/sandbox/i.test(uses[0].replace('SandboxedHtmlFrame', '')), `${path}: ${uses[0]}`)
  }
})
