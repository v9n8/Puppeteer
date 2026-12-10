// Tests for exitAfterDrain: the shims exit only once stdout / stderr flushed.
// Run with: node --test sidecar-proxy/exit-after-drain.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { Writable } from 'node:stream'
import { exitAfterDrain } from './exit-after-drain.mjs'

/** A stream that holds each write's callback until `release(err)`; later writes complete at once. */
function heldStream() {
  const held = []
  let released = false
  const s = new Writable({
    write(_chunk, _enc, cb) {
      if (released) cb()
      else held.push(cb)
    },
  })
  s.release = (err) => {
    released = true
    held.splice(0).forEach((cb) => cb(err))
  }
  return s
}

const settle = () => new Promise((r) => setImmediate(r))

test('exit waits until every stream flushed what it still holds', async () => {
  const out = heldStream()
  const err = heldStream()
  out.write('tail of stdout')
  err.write('tail of stderr')
  const calls = []
  exitAfterDrain(7, { streams: [out, err], exit: (c) => calls.push(c) })
  await settle()
  assert.deepEqual(calls, [])
  out.release()
  await settle()
  assert.deepEqual(calls, [], 'stderr still holds data')
  err.release()
  await settle()
  assert.deepEqual(calls, [7])
})

test('nothing queued: exit at once, nothing written', async () => {
  let writes = 0
  const s = new Writable({
    write(_chunk, _enc, cb) {
      writes++
      cb()
    },
  })
  const calls = []
  exitAfterDrain(3, { streams: [s], exit: (c) => calls.push(c) })
  await settle()
  assert.deepEqual(calls, [3])
  assert.equal(writes, 0)
})

test('reader gone (EPIPE) while flushing: still exits with the code, no unhandled error', async () => {
  const s = heldStream()
  s.write('tail')
  const calls = []
  exitAfterDrain(5, { streams: [s], exit: (c) => calls.push(c) })
  s.release(Object.assign(new Error('write EPIPE'), { code: 'EPIPE' }))
  await settle()
  await settle()
  assert.deepEqual(calls, [5])
})

test('a destroyed stream: still exits once with the code', async () => {
  const s = heldStream()
  s.write('tail')
  s.destroy()
  const calls = []
  exitAfterDrain(4, { streams: [s], exit: (c) => calls.push(c) })
  await settle()
  await settle()
  assert.deepEqual(calls, [4])
})

test('no streams: exit at once with the code', () => {
  const calls = []
  exitAfterDrain(6, { streams: [], exit: (c) => calls.push(c) })
  assert.deepEqual(calls, [6])
})
