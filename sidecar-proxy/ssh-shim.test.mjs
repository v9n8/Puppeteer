// Tests for the ssh/scp shim: its pure helpers, and the shim end to end against
// a fake `ssh` on PATH.
// Run with: node --test sidecar-proxy/ssh-shim.test.mjs
import { test } from 'node:test'
import assert from 'node:assert'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { buildArgs, spawnOptions } from './ssh-shim.mjs'

const HERE = path.dirname(fileURLToPath(import.meta.url))

test('buildArgs prepends -F <config> when config is set', () => {
  assert.deepEqual(
    buildArgs('/tmp/run/config', ['web', 'uname -a']),
    ['-F', '/tmp/run/config', 'web', 'uname -a'],
  )
})

test('buildArgs passes argv through unchanged when config is empty', () => {
  // No config → behave exactly like the real ssh.
  assert.deepEqual(buildArgs('', ['web', 'ls']), ['web', 'ls'])
  assert.deepEqual(buildArgs(undefined, ['web', 'ls']), ['web', 'ls'])
})

test('buildArgs -F lands at the FRONT so the config wins', () => {
  const out = buildArgs('/cfg', ['-p', '2222', 'host'])
  assert.equal(out[0], '-F')
  assert.equal(out[1], '/cfg')
})

test('buildArgs tolerates a missing argv', () => {
  assert.deepEqual(buildArgs('/cfg', undefined), ['-F', '/cfg'])
  assert.deepEqual(buildArgs('', undefined), [])
})

test('spawnOptions passes stdio through and hides the Windows console', () => {
  assert.deepEqual(spawnOptions(), { stdio: 'inherit', windowsHide: true })
})

/** Resolves when `fn()` is truthy; rejects after `ms`. */
async function waitFor(fn, ms, what) {
  for (const end = Date.now() + ms; Date.now() < end;) {
    if (fn()) return
    await new Promise((r) => setTimeout(r, 20))
  }
  throw new Error(`timed out waiting for ${what}`)
}

test('a SIGTERM to the shim reaches the real ssh; the shim exits 143', { skip: process.platform === 'win32' }, async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-ssh-shim-'))
  const ready = path.join(dir, 'READY')
  const mark = path.join(dir, 'MARK')
  // The fake ssh: says it runs, notes a SIGTERM, then dies of it like a real tool.
  fs.writeFileSync(path.join(dir, 'fake.mjs'), `
import fs from 'node:fs'
const onTerm = () => {
  fs.writeFileSync(${JSON.stringify(mark)}, 'TERM')
  process.off('SIGTERM', onTerm)
  process.kill(process.pid, 'SIGTERM')
}
process.on('SIGTERM', onTerm)
fs.writeFileSync(${JSON.stringify(ready)}, String(process.pid))
setInterval(() => {}, 1000)
`)
  // `exec` so the pid the shim spawned is node's, not a shell in between.
  fs.writeFileSync(path.join(dir, 'ssh'), `#!/bin/sh\nexec '${process.execPath}' '${path.join(dir, 'fake.mjs')}' "$@"\n`, { mode: 0o755 })
  const env = { ...process.env, PATH: `${dir}${path.delimiter}${process.env.PATH}` }
  delete env.PUPPETEER_SSH_CONFIG
  const shim = spawn(process.execPath, [path.join(HERE, 'ssh'), 'host'], { env, stdio: 'ignore' })
  const exited = new Promise((r) => shim.on('exit', (code, signal) => r({ code, signal })))
  let timer = null
  try {
    await waitFor(() => fs.existsSync(ready) && fs.readFileSync(ready, 'utf8'), 5000, 'the fake ssh to start')
    shim.kill('SIGTERM')
    const res = await Promise.race([exited, new Promise((r) => { timer = setTimeout(() => r('timeout'), 5000) })])
    assert.equal(fs.existsSync(mark), true, 'the fake ssh got SIGTERM')
    assert.deepEqual(res, { code: 143, signal: null })
  } finally {
    // A pending timer would keep the test process alive for the full 5 s.
    clearTimeout(timer)
    shim.kill('SIGKILL')
    const pid = Number(fs.existsSync(ready) ? fs.readFileSync(ready, 'utf8') : 0)
    if (pid) {
      try {
        process.kill(pid, 'SIGKILL')
      } catch {
        // Already gone.
      }
    }
    fs.rmSync(dir, { recursive: true, force: true })
  }
})
