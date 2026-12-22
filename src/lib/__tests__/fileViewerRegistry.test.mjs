// components/fileViewer/registry.ts: every renderer id of lib/fileKind has a
// lazy component that loads (compiled by Vite, as the app bundles it), the
// shell reads the text exactly for the text renderers, and every fallback link
// points at a registered renderer.
// Run: node --test src/lib/__tests__/fileViewerRegistry.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const T = { timeout: 120_000 }

let vite, RENDERERS, kinds
before(async () => {
  vite = await startVite()
  ;({ RENDERERS } = await vite.load('src/components/fileViewer/registry.ts'))
  kinds = await vite.load('src/lib/fileKind.ts')
}, T)
after(async () => {
  await vite?.close()
})

test('every renderer id has an entry, and nothing else does', () => {
  assert.deepEqual(Object.keys(RENDERERS).sort(), [...kinds.RENDERER_IDS].sort())
  assert.equal(Object.keys(RENDERERS).length, 13)
})

test('each entry is a lazy component whose chunk loads a component', T, async () => {
  for (const [id, entry] of Object.entries(RENDERERS)) {
    assert.equal(typeof entry.component.__asyncLoader, 'function', `${id} is lazy`)
    const comp = await entry.component.__asyncLoader()
    assert.ok(comp && (typeof comp.setup === 'function' || typeof comp.render === 'function'), `${id} loads a component`)
  }
})

test('the shell reads the text for the code, markdown, html and csv renderers only', () => {
  const reads = Object.entries(RENDERERS).filter(([, e]) => e.needsContent).map(([id]) => id).sort()
  assert.deepEqual(reads, ['code', 'csv', 'html', 'markdown'])
  for (const e of Object.values(RENDERERS)) assert.equal(typeof e.needsContent, 'boolean')
  // The kind decides the read: only text files are read.
  for (const kind of ['text', 'image', 'video', 'audio', 'pdf', 'other']) {
    assert.equal(RENDERERS[kinds.primaryRenderer(kind)].needsContent, kind === 'text', kind)
  }
})

test('every fallback link points at a registered renderer; every chain ends', () => {
  for (const id of kinds.RENDERER_IDS) {
    const seen = new Set()
    for (let cur = id; cur; cur = kinds.nextRenderer(cur)) {
      assert.ok(cur in RENDERERS, `${id} → ${cur}`)
      assert.ok(!seen.has(cur), `${id}: cycle at ${cur}`)
      seen.add(cur)
    }
  }
})
