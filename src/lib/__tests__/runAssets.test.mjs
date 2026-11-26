// CA-24: where an image a run log points at lives on disk. Only a fixed name
// shape under the run's own `images/` folder is accepted, so a log line can
// never make the app load an arbitrary file.
// Run: node --test src/lib/__tests__/runAssets.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { assetPath, cachedLogPath } from '../runAssets.ts'

const LOG = '/p/.puppeteer/runs/r1.log'
const OK = 'images/0123456789abcdef.png'

test('a valid ref resolves inside the run folder next to the log', () => {
  assert.equal(assetPath(LOG, 'r1', OK), '/p/.puppeteer/runs/r1/images/0123456789abcdef.png')
  for (const ext of ['jpg', 'gif', 'webp']) {
    assert.equal(assetPath(LOG, 'r1', `images/0123456789abcdef.${ext}`), `/p/.puppeteer/runs/r1/images/0123456789abcdef.${ext}`)
  }
})

test('a Windows log path keeps its separator', () => {
  assert.equal(assetPath('C:\\p\\.puppeteer\\runs\\r1.log', 'r1', OK), 'C:\\p\\.puppeteer\\runs\\r1\\images\\0123456789abcdef.png')
})

test('anything but images/<16 hex>.<png|jpg|gif|webp> is refused', () => {
  for (const bad of [
    '../x.png',
    '/abs.png',
    'images/../../etc/passwd',
    'images/0123456789abcdef.svg',
    'images/0123456789abcde.png',
    'images/0123456789abcdef0.png',
    'images/0123456789ABCDEF.png',
    'images/0123456789abcdef.png/x',
    'mcp-results/0123456789abcdef.png',
    '',
  ]) {
    assert.equal(assetPath(LOG, 'r1', bad), null, bad)
  }
})

test('a log that is not <runs>/<runId>.log (a mirrored transcript) resolves nothing', () => {
  assert.equal(assetPath('/home/u/.claude/projects/x/abc.jsonl', 'r1', OK), null)
  assert.equal(assetPath('/p/.puppeteer/runs/r2.log', 'r1', OK), null)
  assert.equal(assetPath('/p/.puppeteer/runs/xr1.log', 'r1', OK), null)
  assert.equal(assetPath(LOG, '', OK), null)
})

test('cachedLogPath asks once per run for a run log, and asks again after a miss', async () => {
  let calls = 0
  const fetch = async (id) => {
    calls++
    return id === 'r1' ? LOG : null
  }
  assert.equal(await cachedLogPath('r1', fetch), LOG)
  assert.equal(await cachedLogPath('r1', fetch), LOG)
  assert.equal(calls, 1)
  assert.equal(await cachedLogPath('r-none', fetch), null)
  assert.equal(await cachedLogPath('r-none', fetch), null)
  assert.equal(calls, 3)
})

test('cachedLogPath does not keep a failed lookup', async () => {
  let fail = true
  const fetch = async () => {
    if (fail) throw new Error('offline')
    return '/q/.puppeteer/runs/r3.log'
  }
  await assert.rejects(cachedLogPath('r3', fetch))
  fail = false
  assert.equal(await cachedLogPath('r3', fetch), '/q/.puppeteer/runs/r3.log')
})
