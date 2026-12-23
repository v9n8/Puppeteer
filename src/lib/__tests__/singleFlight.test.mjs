// Unit tests for lib/singleFlight.ts `keyedSingleFlight` (one run in flight per
// key) and a source scan that mermaid renders through it, so two updates of a
// streaming answer never start a second parse + render of the same diagram.
// Run: node --test src/lib/__tests__/singleFlight.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { keyedSingleFlight } from '../singleFlight.ts'

function deferred() {
  let resolve, reject
  const promise = new Promise((res, rej) => { resolve = res; reject = rej })
  return { promise, resolve, reject }
}

test('keyedSingleFlight: calls for a pending key share one run and its result', async () => {
  const flight = keyedSingleFlight()
  const runs = []
  const run = () => {
    const d = deferred()
    runs.push(d)
    return d.promise
  }
  const first = flight('dark\ngraph TD', run)
  const second = flight('dark\ngraph TD', run)
  assert.equal(runs.length, 1)
  runs[0].resolve('<svg/>')
  assert.deepEqual(await Promise.all([first, second]), ['<svg/>', '<svg/>'])
})

test('keyedSingleFlight: different keys run separately', async () => {
  const flight = keyedSingleFlight()
  let runs = 0
  const run = (v) => async () => {
    runs += 1
    return v
  }
  const [a, b] = await Promise.all([flight('a', run('A')), flight('b', run('B'))])
  assert.deepEqual([a, b, runs], ['A', 'B', 2])
})

test('keyedSingleFlight: a settled run is cleared, a "not valid yet" result runs again', async () => {
  const flight = keyedSingleFlight()
  let runs = 0
  const run = async () => {
    runs += 1
    return runs === 1 ? null : '<svg/>'
  }
  assert.equal(await flight('k', run), null)
  assert.equal(await flight('k', run), '<svg/>')
  assert.equal(runs, 2)
})

test('keyedSingleFlight: a failed run is cleared, the next call runs again', async () => {
  const flight = keyedSingleFlight()
  let runs = 0
  const run = async () => {
    runs += 1
    if (runs === 1) throw new Error('boom')
    return 'ok'
  }
  await assert.rejects(flight('k', run), /boom/)
  assert.equal(await flight('k', run), 'ok')
  assert.equal(runs, 2)
})

test('mermaid: parse + render go through one keyed flight and the write checks the block is still live', () => {
  const src = readFileSync(new URL('../mermaid.ts', import.meta.url), 'utf8')
  assert.match(src, /import \{ keyedSingleFlight \} from '\.\/singleFlight'/)
  assert.match(src, /= keyedSingleFlight<string \| null>\(\)/)
  assert.match(src, /block\.isConnected/)
  assert.match(src, /block\.dataset\.rendered !== cacheKey/)
})
