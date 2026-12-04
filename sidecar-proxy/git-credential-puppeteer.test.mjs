// Tests for the git credential helper: its pure parts, and the helper process
// itself (it hands out only the run's proxy credential, never an upstream PAT).
// Run with: node --test sidecar-proxy/git-credential-puppeteer.test.mjs
import { test } from 'node:test'
import assert from 'node:assert'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import {
  parseCredentialInput,
  formatCredentialOutput,
  proxyCredential,
  NO_SELECTOR,
} from './git-credential-puppeteer.mjs'

const PROXY_ENV = { PUPPETEER_PROXY_URL: 'http://127.0.0.1:54321', PUPPETEER_PROXY_TOKEN: 'proxy-cred-123' }

test('parseCredentialInput reads key=value pairs', () => {
  const p = parseCredentialInput('protocol=https\nhost=github.com\npath=a/b\n')
  assert.equal(p.protocol, 'https')
  assert.equal(p.host, 'github.com')
  assert.equal(p.path, 'a/b')
})

test('parseCredentialInput stops at the blank line', () => {
  const p = parseCredentialInput('host=github.com\n\nafter=ignored\n')
  assert.equal(p.host, 'github.com')
  assert.ok(!('after' in p))
})

test('parseCredentialInput tolerates CRLF and skips array/empty keys', () => {
  const p = parseCredentialInput('protocol=https\r\nhost=x\r\nwwwauth[]=Basic\r\n=noKey\r\n')
  assert.equal(p.protocol, 'https')
  assert.equal(p.host, 'x')
  assert.ok(!('wwwauth[]' in p))
  assert.ok(!('' in p))
})

test('formatCredentialOutput emits username/password + blank terminator', () => {
  assert.equal(
    formatCredentialOutput({ username: 'x-access-token', password: 'secret' }),
    'username=x-access-token\npassword=secret\n\n',
  )
})

test('formatCredentialOutput omits empty fields', () => {
  assert.equal(formatCredentialOutput({}), '\n')
  assert.equal(formatCredentialOutput({ password: 'p' }), 'password=p\n\n')
  assert.equal(formatCredentialOutput({ username: '', password: 't' }), 'password=t\n\n')
})

test('proxyCredential answers only for the run proxy host', () => {
  assert.deepEqual(proxyCredential({ protocol: 'http', host: '127.0.0.1:54321' }, PROXY_ENV), {
    username: NO_SELECTOR,
    password: 'proxy-cred-123',
  })
  for (const fields of [
    { protocol: 'https', host: 'github.com' },
    { protocol: 'https', host: '127.0.0.1:54321' },
    { protocol: 'http', host: '127.0.0.1:54322' },
    { protocol: 'http', host: '127.0.0.1' },
    { protocol: 'http', host: 'localhost:54321' },
    { protocol: 'http' },
  ]) {
    assert.equal(proxyCredential(fields, PROXY_ENV), null, JSON.stringify(fields))
  }
  // Not wired (a dev server, an old run env) → nothing.
  assert.equal(proxyCredential({ protocol: 'http', host: '127.0.0.1:54321' }, {}), null)
  assert.equal(proxyCredential({ protocol: 'http', host: '127.0.0.1:54321' }, { PUPPETEER_PROXY_URL: PROXY_ENV.PUPPETEER_PROXY_URL }), null)
  assert.equal(proxyCredential({ protocol: 'http', host: '127.0.0.1:54321' }, { ...PROXY_ENV, PUPPETEER_PROXY_URL: 'not a url' }), null)
})

test('proxyCredential carries the picked account as the username', () => {
  const env = { ...PROXY_ENV, PUPPETEER_GIT_ACCOUNT: ' work ' }
  assert.equal(proxyCredential({ protocol: 'http', host: '127.0.0.1:54321' }, env).username, 'work')
})

const here = path.dirname(fileURLToPath(import.meta.url))

/** Run the shipped helper with `stdin` and `env`; resolve its stdout + exit code. */
function runHelper(action, stdin, env) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [path.join(here, 'git-credential-puppeteer'), action], {
      env: { PATH: process.env.PATH, ...env },
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    let out = ''
    let err = ''
    child.stdout.on('data', (d) => (out += d))
    child.stderr.on('data', (d) => (err += d))
    child.on('error', reject)
    child.on('close', (code) => resolve({ out, err, code }))
    child.stdin.end(stdin)
  })
}

// `git credential fill` for github.com in a run shell reaches this helper: it
// must print nothing, even with the old broker env pointing at a broker that
// would hand out a PAT — the helper no longer asks the broker at all.
test('the helper prints no upstream credential and never asks the broker', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-cred-'))
  const endpoint = process.platform === 'win32' ? `\\\\.\\pipe\\${path.basename(dir)}` : path.join(dir, 'b.sock')
  let connections = 0
  const server = net.createServer((c) => {
    connections += 1
    c.end('{"decision":"allow","token":"ghp_SHOULDNEVERPRINT","username":"x"}\n')
  })
  await new Promise((r) => server.listen(endpoint, r))
  try {
    const env = { ...PROXY_ENV, PUPPETEER_BROKER_SOCK: endpoint, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1' }
    const upstream = await runHelper('get', 'protocol=https\nhost=github.com\n\n', env)
    assert.equal(upstream.code, 0)
    assert.equal(upstream.out, '')
    assert.ok(!upstream.err.includes('ghp_'))
    const proxy = await runHelper('get', 'protocol=http\nhost=127.0.0.1:54321\n\n', env)
    assert.equal(proxy.code, 0)
    assert.equal(proxy.out, `username=${NO_SELECTOR}\npassword=proxy-cred-123\n\n`)
    assert.equal((await runHelper('store', 'protocol=http\nhost=127.0.0.1:54321\npassword=x\n\n', env)).out, '')
    assert.equal(connections, 0)
  } finally {
    server.close()
    fs.rmSync(dir, { recursive: true, force: true })
  }
})
