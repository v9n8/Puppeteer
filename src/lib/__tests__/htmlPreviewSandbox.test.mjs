// The app's only iframe (components/SandboxedHtmlFrame.vue) shows pages from disk
// over asset://: the file viewer's HTML preview and an answer's rendered ```html
// block. The asset scope covers every project folder, so with `allow-same-origin`
// the page would share the asset origin and its scripts could fetch() any file in
// them (a key or token kept in a repo) and post it out. Pinned so the flag cannot
// come back quietly, nor a second iframe with its own flags appear.
// The page (agent-written, or from a cloned repo) must not open windows either: without
// `allow-popups` the engine refuses them in the frame; the native layer only denies them
// today because no new-window handler is set, which a later change could quietly undo.
// `srcdoc` and frames built in code are out: they would bypass these tags.
// Two static tags, chosen by the required `scripts` prop: locked (`sandbox=""`: no
// script, no form, no modal) is what the file viewer shows first, since a cloned
// repo's page could draw a fake password form inside the app; the open tag (scripts,
// forms, modals) is for the answer preview and after the user clicks "Run scripts".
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

test('the app has exactly two iframes, both in the shared sandboxed frame', () => {
  assert.deepEqual(iframes().map((i) => i.path), [FRAME, FRAME])
})

test('the locked tag has no flag; the open tag is exactly scripts, forms and modals', () => {
  const tags = iframes().map((i) => i.tag)
  const locked = tags.filter((t) => /\sv-if="!scripts"/.test(t))
  const open = tags.filter((t) => /\sv-else\b/.test(t))
  assert.equal(locked.length, 1, tags.join('\n'))
  assert.equal(open.length, 1, tags.join('\n'))
  assert.deepEqual(sandbox(locked[0]), [])
  assert.deepEqual(sandbox(open[0]).sort(), ['allow-forms', 'allow-modals', 'allow-scripts'])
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
  // Every caller must choose: no optional prop, no hidden default.
  assert.match(frame(), /\bscripts: boolean\b/)
  assert.ok(!/\bscripts\?:/.test(frame()), 'scripts prop is optional')
  assert.ok(!/withDefaults/.test(frame()), 'frame props have defaults')
  for (const { path, code } of files) {
    assert.ok(!/srcdoc/i.test(code), `srcdoc in ${path}`)
    assert.ok(!/createElement\(\s*['"]iframe['"]/i.test(code), `iframe built in code in ${path}`)
    // h('iframe'), createVNode('iframe'), <component is="iframe">: a frame
    // outside the shared tag, whose flags this file would never see.
    if (path !== FRAME) assert.ok(!/['"`]iframe['"`]/i.test(code), `iframe named in code in ${path}`)
    assert.ok(!/(:|v-bind:)sandbox\b/.test(code), `bound sandbox in ${path}`)
  }
})

const VIEWER = 'components/fileViewer/renderers/HtmlRenderer.vue'
const ANSWER = 'components/inlineHtml/InlineHtmlPreview.vue'

test('the file viewer and the answer preview both use the shared frame, passing only scripts', () => {
  const bound = {}
  for (const path of [VIEWER, ANSWER]) {
    const code = files.find((f) => f.path === path)?.code ?? ''
    const uses = code.match(/<SandboxedHtmlFrame\b[^>]*>/g) ?? []
    assert.equal(uses.length, 1, path)
    assert.ok(!/sandbox/i.test(uses[0].replace('SandboxedHtmlFrame', '')), `${path}: ${uses[0]}`)
    const binds = uses[0].match(/[\s:]scripts\b[^\s>]*/g) ?? []
    assert.equal(binds.length, 1, `${path}: ${uses[0]}`)
    const m = binds[0].match(/^\s?:scripts="([^"]+)"$/)
    assert.ok(m, `${path}: scripts not bound as :scripts="…": ${binds[0]}`)
    bound[path] = { code, value: m[1] }
  }
  // The answer's HTML carries its own CSP and keeps running its scripts.
  assert.equal(bound[ANSWER].value, 'true')
  // A file on disk starts locked and locks again on a new file, reload or save.
  const { code, value } = bound[VIEWER]
  assert.match(value, /^\w+$/)
  assert.match(code, new RegExp(`const ${value} = ref\\(false\\)`))
  assert.match(code, /watch\(assetUrl\b/)
})
