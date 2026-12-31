// Unit tests for lib/escapeLayers.ts (which open popover or list takes Escape).
// Run: node --test src/lib/__tests__/escapeLayers.test.mjs
import { test, afterEach } from 'node:test'
import assert from 'node:assert/strict'
import { closeTopEscapeLayer, hasEscapeLayer, pushEscapeLayer, removeEscapeLayer } from '../escapeLayers.ts'
import { pushModal, removeModal } from '../modalStack.ts'

// The stacks are module state: every test removes what it opened.
const opened = []
const layer = (name, closed) => {
  const id = Symbol(name)
  opened.push(id)
  pushEscapeLayer(id, () => closed.push(name))
  return id
}
afterEach(() => {
  for (const id of opened.splice(0)) removeEscapeLayer(id)
  assert.equal(hasEscapeLayer(), false)
})

test('a list open inside a popover takes the Escape, the popover stays', () => {
  const closed = []
  layer('popover', closed)
  layer('list', closed)
  assert.equal(closeTopEscapeLayer(), true)
  assert.deepEqual(closed, ['list'])
})

test('once the list has left, the next Escape closes the popover', () => {
  const closed = []
  layer('popover', closed)
  const list = layer('list', closed)
  closeTopEscapeLayer()
  removeEscapeLayer(list)
  assert.equal(closeTopEscapeLayer(), true)
  assert.deepEqual(closed, ['list', 'popover'])
})

test('nothing open: the Escape is not taken and nothing closes', () => {
  assert.equal(hasEscapeLayer(), false)
  assert.equal(closeTopEscapeLayer(), false)
})

test('opening a layer again moves it on top; removing an unknown one changes nothing', () => {
  const closed = []
  const a = layer('a', closed)
  layer('b', closed)
  pushEscapeLayer(a, () => closed.push('a'))
  removeEscapeLayer(Symbol('unknown'))
  closeTopEscapeLayer()
  assert.deepEqual(closed, ['a'])
})

test('a popover that leaves while its list stays open keeps the list on top', () => {
  const closed = []
  const popover = layer('popover', closed)
  layer('list', closed)
  removeEscapeLayer(popover)
  closeTopEscapeLayer()
  assert.deepEqual(closed, ['list'])
})

test('a dialog opened over an open popover takes the Escape; a list opened inside the dialog still does', () => {
  const closed = []
  layer('popover', closed)
  const palette = Symbol('palette')
  pushModal(palette)
  try {
    assert.equal(closeTopEscapeLayer(), false)
    assert.deepEqual(closed, [])
    const list = layer('list', closed)
    assert.equal(closeTopEscapeLayer(), true)
    removeEscapeLayer(list)
    assert.deepEqual(closed, ['list'])
  } finally {
    removeModal(palette)
  }
  assert.equal(closeTopEscapeLayer(), true)
  assert.deepEqual(closed, ['list', 'popover'])
})
