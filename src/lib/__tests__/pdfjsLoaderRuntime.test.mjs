// Runtime test for lib/pdfjsLoader.ts (pdf.js on first use), loaded through
// Vite with pdfjs-dist replaced by a fixture that can fail to load. The worker
// URL comes from the real `?url` import. Each test gets a fresh Vite server:
// its module runner keeps a module's evaluation error, so a failed fixture
// cannot load later in the same server.
//
// Run: node --test src/lib/__tests__/pdfjsLoaderRuntime.test.mjs
import { test, afterEach } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { startVite } from './codexContextRuntime/vite.mjs'

const REAL_PDFJS = fileURLToPath(import.meta.resolve('pdfjs-dist'))
const FIXTURE = fileURLToPath(new URL('./pdfjsLoader/fakePdfjs.mjs', import.meta.url))
const T = { timeout: 120_000 }

let vite
async function freshLoader() {
  delete globalThis.__fakePdfjsLoads
  vite = await startVite({ [REAL_PDFJS]: FIXTURE }, { noExternal: ['pdfjs-dist'] })
  return (await vite.load('src/lib/pdfjsLoader.ts')).loadPdfjs
}
afterEach(async () => {
  delete globalThis.__fakePdfjsFail
  await vite?.close()
})

test('pdf.js loads on the first call only, once, with the worker URL set', T, async () => {
  const loadPdfjs = await freshLoader()
  assert.equal(globalThis.__fakePdfjsLoads, undefined, 'not loaded with the module')
  const first = loadPdfjs()
  const lib = await first
  assert.match(lib.GlobalWorkerOptions.workerSrc, /pdf\.worker\.min\.mjs/)
  assert.equal(loadPdfjs(), first, 'the same promise afterwards')
  assert.equal(await loadPdfjs(), lib)
  assert.equal(globalThis.__fakePdfjsLoads, 1)
})

test('a failed load rejects and is not kept: the next call imports again', T, async () => {
  const loadPdfjs = await freshLoader()
  globalThis.__fakePdfjsFail = true
  const failed = loadPdfjs()
  await assert.rejects(failed, /fixture pdf\.js chunk failed to load/)
  const retry = loadPdfjs()
  assert.notEqual(retry, failed)
  await assert.rejects(retry, /fixture pdf\.js chunk failed to load/)
})
