// Regression test: how the codex child process fails or ends must reach the broker.
//   1. codex cannot be started (ENOENT) → a friendly `_puppeteer_error` (no
//      "Uncaught", no stack), then `_puppeteer_closed`, exit non-zero;
//   2. codex takes a while to exit on our SIGTERM → `_puppeteer_closed` still goes out;
//   3. codex closed its stdin and the sidecar writes to it (EPIPE; EOF on Windows) → no
//      "Uncaught" error; the session ends through codex's exit as usual.
// Plus codex-child.mjs on its own (fake child), which also runs on Windows.
import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { waitExit, watchChild } from './codex-child.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const isWin = process.platform === 'win32'
const checks = {}
function check(name, fn) {
  try { fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

// Runs the sidecar; `onLine(msg, child)` sees every protocol line.
function run(extraEnv, onLine) {
  return new Promise((resolve) => {
    const cwd = mkdtempSync(join(tmpdir(), 'puppeteer-codex-child-'))
    const env = { ...process.env, ...extraEnv }
    delete env.PUPPETEER_RESUME_SESSION
    const child = spawn('node', [join(here, 'index.mjs')], { cwd, stdio: ['pipe', 'pipe', 'pipe'], env })
    const out = []
    const timer = setTimeout(() => { child.kill('SIGKILL'); resolve({ out, code: 'timeout' }) }, 15_000)
    let buf = ''
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString()
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim()
        buf = buf.slice(nl + 1)
        if (!line) continue
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        out.push(msg)
        onLine?.(msg, child)
      }
    })
    child.stdin.on('error', () => {}) // the sidecar may be gone before the test writes
    child.on('exit', (code) => { clearTimeout(timer); resolve({ out, code }) })
  })
}
const send = (child, obj) => child.stdin.write(JSON.stringify(obj) + '\n')
const indexOfType = (out, type) => out.findIndex((m) => m.type === type)
const uncaught = (out) => out.filter((m) => m.type === '_puppeteer_error' && String(m.error).includes('Uncaught'))

// 1. Spawn failure. Every session runs `codex mcp list` first (spawnSync, its
// own friendly refusal when the bin is missing), so the bin answers it and
// deletes itself: the app-server spawn then fails with ENOENT. A shell script
// cannot be spawned without a shell on Windows; codex-child.mjs's own cases
// below cover the handler there.
if (isWin) {
  console.log('::notice::test-child-errors: spawn-failure case skipped on Windows (needs a shell-script bin)')
} else {
  const missing = join(mkdtempSync(join(tmpdir(), 'puppeteer-codex-missing-')), 'vanishing-codex')
  writeFileSync(missing, '#!/bin/sh\nrm -f "$0"\necho "[]"\n', { mode: 0o755 })
  const r = await run({ PUPPETEER_CODEX_NO_TOOLS: '1', PUPPETEER_CODEX_PATH: missing })
  const errAt = indexOfType(r.out, '_puppeteer_error')
  const error = String(r.out[errAt]?.error)
  check('spawn failure: friendly error', () => {
    assert.ok(errAt >= 0, 'no _puppeteer_error')
    assert.ok(!error.includes('Uncaught'), error)
    assert.ok(!error.includes('\n    at '), error)
    assert.ok(error.includes('ENOENT') && error.includes(missing), error)
  })
  check('spawn failure: closed once, after the error', () => {
    assert.ok(indexOfType(r.out, '_puppeteer_closed') > errAt, JSON.stringify(r.out.map((m) => m.type)))
    assert.equal(r.out.filter((m) => m.type === '_puppeteer_closed').length, 1, JSON.stringify(r.out.map((m) => m.type)))
  })
  check('spawn failure: exit non-zero', () => assert.ok(r.code !== 0 && r.code !== 'timeout', `exit ${r.code}`))
}

// 2. Slow exit on SIGTERM after a turn: stdin closes once the turn result is
// out, so the sidecar kills codex itself. On Windows kill() terminates at once
// (no POSIX signals), so the case passes there without the slow exit.
{
  const r = await run({
    PUPPETEER_CODEX_PATH: join(here, 'test-fixture-slow-sigterm.mjs'),
    PUPPETEER_FIXTURE_USAGE: JSON.stringify({ turns: [{}] }),
  }, (msg, child) => {
    if (msg.type === '_puppeteer_ready') send(child, { type: 'prompt', text: 'go' })
    if (msg.type === 'result') child.stdin.end()
  })
  check('slow SIGTERM: closed', () => {
    const closed = r.out.find((m) => m.type === '_puppeteer_closed')
    assert.deepEqual(closed && { code: closed.code, signal: closed.signal }, { code: 0, signal: null }, JSON.stringify(r.out.map((m) => m.type)))
  })
  check('slow SIGTERM: exit 0', () => assert.equal(r.code, 0))
}

// 3. Write after codex closed its stdin: the fixture closes it ~50 ms after
// turn/start (the turn never completes) and exits 1.5 s later; the interrupt
// sent 500 ms after the prompt makes the sidecar write `turn/interrupt` to it.
// Skipped on Windows: closeSync(0) on a Windows pipe is unproven there; the
// EPIPE / EOF cases of codex-child.mjs below cover the handler.
if (isWin) {
  console.log('::notice::test-child-errors: write-after-stdin-closed case skipped on Windows (closeSync(0) fixture)')
} else {
  const r = await run({
    PUPPETEER_CODEX_PATH: join(here, 'test-fixture-slow-sigterm.mjs'),
    PUPPETEER_FIXTURE_DROP_STDIN: '1',
    PUPPETEER_FIXTURE_USAGE: JSON.stringify({ turns: [{ skipCompleted: true }] }),
  }, (msg, child) => {
    if (msg.type !== '_puppeteer_ready') return
    send(child, { type: 'prompt', text: 'go' })
    setTimeout(() => send(child, { type: 'interrupt' }), 500)
  })
  check('write after stdin closed: no uncaught error', () => assert.deepEqual(uncaught(r.out), []))
  check('write after stdin closed: the interrupt was written and failed', () => {
    assert.ok(r.out.some((m) => m.type === '_puppeteer_log' && String(m.text).includes('Interrupt not applied')), JSON.stringify(r.out.map((m) => m.type)))
  })
  check('write after stdin closed: closed', () => assert.ok(indexOfType(r.out, '_puppeteer_closed') >= 0, JSON.stringify(r.out.map((m) => m.type))))
}

// codex-child.mjs with a fake child: what each error leads to.
function fakeChild(pid) {
  const child = new EventEmitter()
  Object.assign(child, { pid, exitCode: null, signalCode: null, stdin: new EventEmitter() })
  return child
}
function watched(pid) {
  const child = fakeChild(pid)
  const calls = []
  watchChild(child, '/x/codex', (type, extra) => calls.push([type, extra]), (...a) => calls.push(['exit', a]))
  return { child, calls }
}
{
  const { child, calls } = watched(undefined)
  child.emit('error', Object.assign(new Error('spawn /x/codex ENOENT'), { code: 'ENOENT' }))
  check('watchChild: spawn failure reports, closes, exits 1', () => assert.deepEqual(calls, [
    ['_puppeteer_error', { error: 'Could not start codex (ENOENT): /x/codex' }],
    ['_puppeteer_closed', { code: 1, signal: null }],
    ['exit', [1, 1]],
  ]))
}
{
  const { child, calls } = watched(42)
  check('watchChild: EPIPE on stdin is dropped', () => {
    child.stdin.emit('error', Object.assign(new Error('write EPIPE'), { code: 'EPIPE' }))
    assert.deepEqual(calls, [])
  })
  check('watchChild: EOF on stdin is dropped', () => {
    child.stdin.emit('error', Object.assign(new Error('write EOF'), { code: 'EOF' }))
    assert.deepEqual(calls, [])
  })
  check('watchChild: another stdin error is thrown', () => {
    assert.throws(() => child.stdin.emit('error', Object.assign(new Error('boom'), { code: 'EIO' })), /boom/)
  })
  check('watchChild: an error of a started child is thrown', () => {
    assert.throws(() => child.emit('error', new Error('kill failed')), /kill failed/)
    assert.deepEqual(calls, [])
  })
}
{
  const child = fakeChild(42)
  const waiting = waitExit(child, 5_000)
  child.emit('exit', 0, null)
  const exited = await waiting
  check('waitExit: true on exit', () => assert.equal(exited, true))
  const slow = await waitExit(fakeChild(42), 20)
  check('waitExit: false after the timeout', () => assert.equal(slow, false))
  const gone = Object.assign(fakeChild(42), { exitCode: 0 })
  const already = await waitExit(gone, 5_000)
  check('waitExit: true at once when already exited', () => assert.equal(already, true))
}

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ checks, pass }))
process.exit(pass ? 0 : 1)
