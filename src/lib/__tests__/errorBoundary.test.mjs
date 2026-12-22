// Unit tests for lib/errorBoundary.ts: which Vue `info` an ErrorBoundary takes
// over for (setup / render / async loader, dev label or production code), and
// the one-line description of a thrown value shown on its card.
// Run: node --test src/lib/__tests__/errorBoundary.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { describeError, isFatalRenderError } from '../errorBoundary.ts'

const PROD = (code) => `https://vuejs.org/error-reference/#runtime-${code}`

test('setup, render and async loader errors are fatal, in dev labels and production codes', () => {
  for (const info of ['setup function', 'render function', 'async component loader', PROD(0), PROD(1), PROD(13), 'runtime-1']) {
    assert.equal(isFatalRenderError(info), true, info)
  }
})

test('errors that leave the pane usable are not fatal', () => {
  const infos = [
    'native event handler', 'component event handler', 'watcher callback', 'watcher getter', 'mounted hook',
    'scheduler flush', 'app errorHandler', PROD(3), PROD(5), PROD(6), PROD(10), PROD(14), 'm', '', undefined, null,
  ]
  for (const info of infos) assert.equal(isFatalRenderError(info), false, String(info))
})

test('describeError gives one short line for any thrown value', () => {
  assert.equal(describeError(new Error('boom')), 'boom')
  assert.equal(describeError(new TypeError('')), 'TypeError')
  assert.equal(describeError('plain'), 'plain')
  assert.equal(describeError(undefined), 'undefined')
  assert.equal(describeError(42), '42')
  assert.equal(describeError(new Error('a\nb')), 'a b', 'newlines folded')
})

test('a thrown object is named by its tag only: its fields never reach the card or the log', () => {
  assert.equal(describeError({ token: 'secret', path: '/home/u/file' }), '[object Object]')
  assert.equal(describeError(['secret']), '[object Array]')
  class Payload { constructor() { this.prompt = 'secret prompt' } }
  assert.equal(describeError(new Payload()), '[object Payload]')
  assert.equal(describeError(Object.create(null)), '[object Object]')
  const cyclic = {}
  cyclic.self = cyclic
  assert.equal(describeError(cyclic), '[object Object]')
})
