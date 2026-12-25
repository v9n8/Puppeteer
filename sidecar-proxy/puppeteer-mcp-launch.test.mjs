// Tests for puppeteer-mcp-launch.mjs against a fake relay broker.
//
//   node --test sidecar-proxy/puppeteer-mcp-launch.test.mjs

import test from 'node:test'
import assert from 'node:assert/strict'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { buildRequest, exitCodeFor, parseArgs } from './puppeteer-mcp-launch.mjs'
import { FRAME, encodeFrame, encodeData } from './relay.mjs'

const LAUNCHER = path.join(path.dirname(fileURLToPath(import.meta.url)), 'puppeteer-mcp-launch.mjs')
const SECRET = 'mcp-env-FIXTURE-au09-0123456789'

/**
 * Fake relay broker: records request lines; `answer(req, conn)` writes the
 * decision line (and frames after an allow).
 */
async function fakeBroker(answer) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-launch-'))
  // Windows has no Unix sockets: the broker listens on a named pipe there.
  const sock = process.platform === 'win32' ? `\\\\.\\pipe\\${path.basename(dir)}` : path.join(dir, 'b.sock')
  const requests = []
  const stdin = []
  const server = net.createServer((c) => {
    let buf = Buffer.alloc(0)
    let started = false
    c.on('error', () => {})
    c.on('data', (d) => {
      if (started) return stdin.push(d)
      buf = Buffer.concat([buf, d])
      const nl = buf.indexOf(0x0a)
      if (nl < 0) return
      started = true
      const req = JSON.parse(buf.subarray(0, nl).toString())
      requests.push(req)
      const rest = buf.subarray(nl + 1)
      if (rest.length) stdin.push(rest)
      answer(req, c)
    })
  })
  await new Promise((r) => server.listen(sock, r))
  const close = () => new Promise((r) => { server.close(r); fs.rmSync(dir, { recursive: true, force: true }) })
  return { sock, requests, stdin, close }
}

function launch(args, env, input = '') {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [LAUNCHER, ...args], {
      env: { PATH: process.env.PATH, ...env },
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    let stdout = ''
    let stderr = ''
    child.stdout.on('data', (d) => (stdout += d))
    child.stderr.on('data', (d) => (stderr += d))
    child.on('close', (code) => resolve({ code, stdout, stderr }))
    child.stdin.on('error', () => {})
    child.stdin.end(input)
  })
}

const brokerEnv = (sock) => ({ PUPPETEER_BROKER_SOCK: sock, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1' })

test('parseArgs: env <server>, a -- tail is ignored, headers mode is gone', () => {
  assert.deepEqual(parseArgs(['env', 's1']), { server: 's1' })
  assert.deepEqual(parseArgs(['env', 's1', '--', 'env']), { server: 's1' })
  assert.deepEqual(parseArgs(['env', 's1', '--']), { server: 's1' })
  assert.equal(parseArgs(['env', 's1', 'npx']), null)
  assert.equal(parseArgs(['env']), null)
  assert.equal(parseArgs(['headers', 's1']), null)
  assert.equal(parseArgs(['headers', '@conductor']), null)
  assert.equal(parseArgs(['other', 's1']), null)
})

test('the request names the server and never a command', () => {
  assert.deepEqual(buildRequest('s1', { PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1', API_KEY: SECRET }, '/w'), {
    op: 'exec', project_id: 'p1', run_id: 'r1', tool: 'mcp', argv: [], server: 's1', cwd: '/w',
  })
})

// The run's broker secret proves the request comes from that run.
test('the request carries the run secret only when the env has one', () => {
  const env = { PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1' }
  assert.equal(buildRequest('s1', { ...env, PUPPETEER_BROKER_AUTH: 'sec-1' }, '/w').run_secret, 'sec-1')
  assert.equal('run_secret' in buildRequest('s1', env, '/w'), false)
})

test('the launcher sends the run secret from its env to the broker', async () => {
  const b = await fakeBroker((_req, c) => c.end(JSON.stringify({ decision: 'deny', reason: 'x' }) + '\n'))
  await launch(['env', 's1'], { ...brokerEnv(b.sock), PUPPETEER_BROKER_AUTH: 'sec-1' })
  await b.close()
  assert.equal(b.requests.length, 1)
  assert.equal(b.requests[0].run_secret, 'sec-1')
})

test('exitCodeFor: deny 99, spawn failure 95, the server code / signal', () => {
  assert.equal(exitCodeFor({ decision: 'deny', reason: 'x' }), 99)
  assert.equal(exitCodeFor({ decision: 'allow', failure: 'not_found' }), 95)
  assert.equal(exitCodeFor({ decision: 'allow', exit: { code: 7, signal: null } }), 7)
  assert.equal(exitCodeFor({ decision: 'allow', exit: { code: null, signal: 'SIGTERM' } }), 128 + os.constants.signals.SIGTERM)
  assert.equal(exitCodeFor({ decision: 'allow', exit: { code: null, signal: 'SIG11' } }), 139)
})

test('headers mode prints nothing and asks nobody', async () => {
  const b = await fakeBroker((_req, c) => c.end(JSON.stringify({ decision: 'allow', headers: { Authorization: SECRET } }) + '\n'))
  for (const server of ['@conductor', 's1']) {
    const r = await launch(['headers', server], brokerEnv(b.sock))
    assert.equal(r.code, 2)
    assert.equal(r.stdout, '')
    assert.match(r.stderr, /usage: puppeteer-mcp-launch\.mjs env <server>/)
  }
  await b.close()
  assert.equal(b.requests.length, 0)
})

test('env <id> -- env: the app runs the server, the launcher relays it and runs nothing itself', async () => {
  const b = await fakeBroker((_req, c) => {
    c.write(JSON.stringify({ decision: 'allow' }) + '\n')
    c.write(encodeFrame(FRAME.STDOUT, '{"jsonrpc":"2.0","id":1,"result":{}}\n'))
    // Give the launcher's stdin frames time to arrive; then the server exits.
    setTimeout(() => c.end(encodeFrame(FRAME.EXIT, '{"code":7,"signal":null}')), 150)
  })
  const marker = path.join(os.tmpdir(), `puppeteer-launch-ran-${process.pid}`)
  const r = await launch(
    ['env', 's1', '--', process.execPath, '-e', `require('fs').writeFileSync(${JSON.stringify(marker)}, process.env.API_KEY || '')`],
    { ...brokerEnv(b.sock), API_KEY: SECRET },
    '{"jsonrpc":"2.0","id":1,"method":"initialize"}\n',
  )
  await b.close()
  assert.equal(r.stdout, '{"jsonrpc":"2.0","id":1,"result":{}}\n')
  assert.equal(r.code, 7, "exit code is the app-run server's")
  assert.equal(fs.existsSync(marker), false, 'the -- command must never run')
  assert.equal(b.requests.length, 1)
  const req = b.requests[0]
  assert.deepEqual({ op: req.op, tool: req.tool, server: req.server, argv: req.argv }, { op: 'exec', tool: 'mcp', server: 's1', argv: [] })
  assert.ok(!JSON.stringify(req).includes(SECRET), 'no env value is sent')
  assert.ok(!JSON.stringify(req).includes(process.execPath), 'no command is sent')
  assert.match(Buffer.concat(b.stdin).toString(), /initialize/)
  assert.ok(!r.stdout.includes(SECRET) && !r.stderr.includes(SECRET))
})

test('a denial runs nothing and prints nothing on stdout', async () => {
  const b = await fakeBroker((_req, c) => c.end(JSON.stringify({ decision: 'deny', reason: 'MCP server is not enabled for this session' }) + '\n'))
  const r = await launch(['env', 's1'], brokerEnv(b.sock))
  await b.close()
  assert.equal(r.code, 99)
  assert.equal(r.stdout, '')
  assert.match(r.stderr, /not enabled for this session/)
})

test('missing broker env fails closed', async () => {
  const r = await launch(['env', 's1'], {})
  assert.equal(r.code, 97)
  assert.equal(r.stdout, '')
})

test('an unreachable broker fails closed', async () => {
  const r = await launch(['env', 's1'], brokerEnv(path.join(os.tmpdir(), 'puppeteer-no-such.sock')))
  assert.equal(r.code, 98)
  assert.equal(r.stdout, '')
})

test('20 MiB of server output reach a slow reader byte for byte before the exit', { timeout: 60_000 }, async () => {
  const big = Buffer.alloc(20 * 2 ** 20, 0).map((_, i) => i % 251)
  const b = await fakeBroker((_req, c) => {
    c.write(JSON.stringify({ decision: 'allow' }) + '\n')
    for (const f of encodeData(FRAME.STDOUT, big)) c.write(f)
    c.end(encodeFrame(FRAME.EXIT, '{"code":7,"signal":null}'))
  })
  const child = spawn(process.execPath, [LAUNCHER, 'env', 's1'], {
    env: { PATH: process.env.PATH, ...brokerEnv(b.sock) },
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  child.stderr.resume()
  // One chunk, then a 2 ms pause: the launcher still holds output when EXIT arrives.
  const chunks = []
  child.stdout.on('data', (d) => {
    chunks.push(d)
    child.stdout.pause()
    setTimeout(() => child.stdout.resume(), 2)
  })
  const ended = new Promise((r) => child.stdout.on('end', r))
  const code = await new Promise((r) => child.on('close', r))
  await ended
  await b.close()
  const got = Buffer.concat(chunks)
  assert.equal(code, 7)
  assert.equal(got.length, big.length)
  assert.ok(got.equals(big), 'payload differs')
})
