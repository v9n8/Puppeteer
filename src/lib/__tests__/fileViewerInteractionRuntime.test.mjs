// Runtime tests of the file viewer's per-file cleanup and pointer input, on the
// shared harness (./fileViewerRuntime/harness.mjs) with a 500 px box, so the
// image renderer computes its fit size: leaving a PDF destroys its pdf.js
// task, the next image is fitted afresh, and only Ctrl/Cmd + wheel zooms.
//
// Run: node --test src/lib/__tests__/fileViewerInteractionRuntime.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { setupViewerVite, setBoxWidth, mount, dispatch, textOf, settle, L, T } from './fileViewerRuntime/harness.mjs'

setBoxWidth(500)
setupViewerVite()

test('leaving a PDF destroys its pdf.js loading task once', T, async () => {
  const m = await mount({ path: 'doc/a.pdf' })
  await m.until(() => globalThis.__fakePdf.textLayers === 2, 'both pages rendered')
  const destroyed = globalThis.__fakePdf.destroyed
  await m.open({ path: 'src/a.ts' })
  assert.equal(globalThis.__fakePdf.destroyed, destroyed + 1, 'the PDF renderer unmounted: its task was destroyed')
  m.unmount()
})

test('the next image is fitted afresh: the previous natural size is forgotten until its own load', T, async () => {
  const m = await mount({ path: 'img/a.png' })
  const img = () => m.byTag('img')[0]
  dispatch(img(), 'load', { target: { naturalWidth: 400, naturalHeight: 300 } })
  await settle()
  assert.equal(img().style.maxWidth, 'none', 'natural size known: explicit fit box')
  assert.equal(img().style.width, '400px')
  await m.open({ path: 'img/b.jpg' })
  assert.equal(img().style.maxWidth, '100%', 'new file, not loaded yet: back to the CSS fit')
  m.unmount()
})

test('Ctrl/Cmd + wheel zooms the image; a plain wheel leaves the zoom', T, async () => {
  const m = await mount({ path: 'img/a.png' })
  const box = () => m.byTag('img')[0].parentNode
  const pct = () => textOf(m.button(L.resetZoom))
  const wheel = async (init) => {
    dispatch(box(), 'wheel', { deltaY: -100, clientX: 0, clientY: 0, ctrlKey: false, metaKey: false, ...init })
    await settle()
  }
  await wheel({})
  assert.equal(pct(), '100%', 'plain wheel: no zoom')
  await wheel({ ctrlKey: true })
  assert.equal(pct(), '110%', 'Ctrl + wheel up: zoom in')
  await wheel({ metaKey: true, deltaY: 100 })
  assert.equal(pct(), '100%', 'Cmd + wheel down: zoom out')
  m.unmount()
})
