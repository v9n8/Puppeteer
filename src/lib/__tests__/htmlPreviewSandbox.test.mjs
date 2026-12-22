// The HTML preview iframe (components/fileViewer/renderers/HtmlRenderer.vue, a
// renderer of components/FileViewer.vue) renders a file from disk
// over asset://, whose scope covers every project folder. With `allow-same-origin`
// the page shares the asset origin, so its scripts could fetch() any file in them
// (a key or token kept in a repo) and post it out. Pinned so the flag cannot come back quietly.
// The page (agent-written, or from a cloned repo) must not open windows either: without
// `allow-popups` the engine refuses them in the frame; the native layer only denies them
// today because no new-window handler is set, which a later change could quietly undo.
// Run: node --test src/lib/__tests__/htmlPreviewSandbox.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'

// The shell and every file of its renderers: an iframe anywhere in the viewer is checked.
const viewerDir = new URL('../../components/fileViewer/', import.meta.url)
const viewerFiles = [
  new URL('../../components/FileViewer.vue', import.meta.url),
  ...readdirSync(viewerDir, { recursive: true }).filter((f) => f.endsWith('.vue')).map((f) => new URL(f, viewerDir)),
]
const viewer = viewerFiles.map((f) => readFileSync(f, 'utf8')).join('\n')

function iframeSandboxes() {
  const iframes = viewer.match(/<iframe\b[^>]*>/g) ?? []
  assert.ok(iframes.length > 0, 'iframe not found in the file viewer')
  return iframes.map((tag) => {
    const m = tag.match(/\ssandbox="([^"]*)"/)
    assert.ok(m, `iframe without a static sandbox attribute: ${tag}`)
    return m[1].split(/\s+/).filter(Boolean)
  })
}

test('the HTML preview iframe has an opaque origin (no allow-same-origin)', () => {
  for (const flags of iframeSandboxes()) {
    assert.ok(!flags.includes('allow-same-origin'), flags.join(' '))
  }
})

test('the HTML preview still runs its own scripts', () => {
  for (const flags of iframeSandboxes()) {
    assert.ok(flags.includes('allow-scripts'), flags.join(' '))
  }
})

test('the HTML preview cannot open windows or navigate the app', () => {
  const banned = [
    'allow-popups',
    'allow-popups-to-escape-sandbox',
    'allow-top-navigation',
    'allow-top-navigation-by-user-activation',
    'allow-top-navigation-to-custom-protocols',
  ]
  for (const flags of iframeSandboxes()) {
    for (const flag of banned) assert.ok(!flags.includes(flag), `sandbox has ${flag}: ${flags.join(' ')}`)
  }
})
