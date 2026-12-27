// useDragSort swallows the click that trails a drag, and only that one: once the
// drag ends or is cancelled, the next click (e.g. Enter/Space on the tab) works.
// Loads the real composable with its vue import rewritten; window/document stubbed.
// Run: node --test src/lib/__tests__/dragSortClickFlag.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const vue = pathToFileURL(path.join(root, 'node_modules/vue/index.mjs')).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'drag-sort-click-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const file = path.join(tmp, 'useDragSort.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/composables/useDragSort.ts'), 'utf8')
  .replace("from 'vue'", `from '${vue}'`))

// Stubbed only after the import: vue's runtime-dom touches a real document on load.
const { useDragSort } = await import(pathToFileURL(file).href)
const listeners = new Map()
globalThis.window = {
  addEventListener: (type, fn) => listeners.set(type, fn),
  removeEventListener: (type) => listeners.delete(type),
}
globalThis.document = { body: { style: {} } }
const fire = (type, e = {}) => listeners.get(type)?.(e)
const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

function setup() {
  const item = { getBoundingClientRect: () => ({ left: 0, top: 0, width: 40, height: 20 }) }
  const container = { value: { querySelectorAll: () => [item, item] } }
  return useDragSort({ container, onDrop: () => {} })
}

function drag(sort) {
  sort.start(0, { button: 0, clientX: 0, clientY: 0 })
  fire('pointermove', { clientX: 30, clientY: 0 })
  assert.equal(sort.isDragging.value, true)
}

test('the click fired by the drop is swallowed, a later click is not', async () => {
  const sort = setup()
  drag(sort)
  fire('pointerup')
  assert.equal(sort.clickWasDrag(), true)
  drag(sort)
  fire('pointerup')
  await tick()
  assert.equal(sort.clickWasDrag(), false)
})

test('a drag released where no click follows does not eat the next click', async () => {
  const sort = setup()
  drag(sort)
  fire('pointerup')
  await tick()
  assert.equal(sort.clickWasDrag(), false)
})

test('a cancelled drag does not eat the next click', async () => {
  const sort = setup()
  drag(sort)
  fire('pointercancel')
  await tick()
  assert.equal(sort.clickWasDrag(), false)
})

test('a plain click with no drag is never swallowed', () => {
  const sort = setup()
  sort.start(0, { button: 0, clientX: 0, clientY: 0 })
  fire('pointerup')
  assert.equal(sort.clickWasDrag(), false)
})
