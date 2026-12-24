#!/usr/bin/env node
// Deterministic tests of the context window probe (context-probe.mjs): one line per
// model with the window `getContextUsage()` reports, errors per model, the request
// checks, and that the process always exits. No CLI, no network: the Agent SDK is
// replaced by test-fixtures/mock-sdk.mjs (MOCK_CONTEXT_PROBE, MOCK_CALLS_FILE).
//
// Run: node test-context-probe.mjs   (from the sidecar/ dir)

import { spawn } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, existsSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))

// Run the probe on the mock SDK with `input` on stdin; resolves with its stdout
// lines, exit code, stderr, the calls the mock SDK saw and how long it took.
function runProbe(input, env = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'context-probe-'))
  const callsFile = join(dir, 'calls.jsonl')
  return new Promise((resolve, reject) => {
    const started = Date.now()
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'context-probe.mjs')],
      {
        cwd: here,
        env: { ...process.env, CLAUDE_CONFIG_DIR: join(tmpdir(), 'context-probe-no-config'), MOCK_CALLS_FILE: callsFile, ...env },
        stdio: ['pipe', 'pipe', 'pipe'],
      },
    )
    let out = ''
    let err = ''
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      rmSync(dir, { recursive: true, force: true })
      reject(new Error(`probe did not exit in time. Saw: ${out}`))
    }, 10_000)
    child.stdout.on('data', (chunk) => { out += chunk.toString() })
    child.stderr.on('data', (chunk) => { err += chunk.toString() })
    child.on('exit', (code) => {
      clearTimeout(timer)
      const calls = existsSync(callsFile) ? readFileSync(callsFile, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []
      rmSync(dir, { recursive: true, force: true })
      resolve({ code, err, calls, ms: Date.now() - started, lines: out.split('\n').filter(Boolean).map((l) => JSON.parse(l)) })
    })
    child.stdin.on('error', () => { /* the probe may exit before reading all of it */ })
    child.stdin.end(input)
  })
}

const request = (models, extra = {}) => JSON.stringify({ type: 'context_probe', models, ...extra }) + '\n'
const window = (model, maxTokens, reported = model) => ({ type: '_puppeteer_context_window', model, reported, maxTokens })
const callsOf = (calls, method) => calls.filter((c) => c.method === method)

const tests = []
const test = (name, fn) => tests.push({ name, fn })

test('one line per model, in request order, with the reported maxTokens', async () => {
  const answers = { 'claude-opus-5-5': 400000, 'claude-sonnet-5-5': { model: 'claude-sonnet-5-5-x', maxTokens: 1000000, rawMaxTokens: 7 } }
  const { code, lines } = await runProbe(request(['claude-opus-5-5', 'claude-sonnet-5-5', 'claude-opus-5-5']), { MOCK_CONTEXT_PROBE: JSON.stringify(answers) })
  assert.equal(code, 0)
  // The duplicate is dropped; maxTokens is the live field, not rawMaxTokens.
  assert.deepEqual(lines, [window('claude-opus-5-5', 400000), window('claude-sonnet-5-5', 1000000, 'claude-sonnet-5-5-x')])
})

test('each query opens without persistence or MCP, asks only the summary, and sends no prompt', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'context-probe-cwd-'))
  try {
    const { code, calls, err } = await runProbe(request(['a', 'b'], { cwd: dir }), { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1000, b: 2000 }) })
    assert.equal(code, 0)
    const queries = callsOf(calls, 'query')
    assert.deepEqual(queries.map((q) => q.options.model), ['a', 'b'])
    for (const { options } of queries) {
      assert.equal(options.persistSession, false)
      assert.deepEqual(options.mcpServers, {})
      assert.equal(options.strictMcpConfig, true)
      assert.equal(options.cwd, dir)
      assert.equal(options.stderr, 'function')
      assert.equal(options.pathToClaudeCodeExecutable, undefined)
      // No user / project hook runs, as in a live run; the settings files still load
      // so the account's auth and model settings decide the window.
      assert.deepEqual(options.settings, { disableAllHooks: true })
      assert.equal(options.settingSources, undefined)
      // Over stdin, like a run's settings: the bundled CLI reads them there.
      assert.equal(options.settingsDelivery, 'initialize')
    }
    assert.deepEqual(callsOf(calls, 'getContextUsage').map((c) => c.opts), [{ detail: 'summary' }, { detail: 'summary' }])
    // The prompt stream never yields; it ends once the model is done.
    assert.deepEqual(callsOf(calls, 'prompt').map((c) => c.done), [true, true])
    assert.equal(callsOf(calls, 'close').length, 2)
    // Nothing else of the SDK is called (the live setters report on stderr).
    assert.deepEqual([...new Set(calls.map((c) => c.method))].sort(), ['close', 'getContextUsage', 'prompt', 'query'])
    assert.ok(!err.includes('mock_call'), err)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('without cwd the query gets none', async () => {
  const { calls } = await runProbe(request(['a']), { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1000 }) })
  assert.equal(callsOf(calls, 'query')[0].options.cwd, undefined)
})

test('a null cwd is like no cwd', async () => {
  const { code, lines, calls } = await runProbe(request(['a'], { cwd: null }), { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1000 }) })
  assert.equal(code, 0)
  assert.deepEqual(lines, [window('a', 1000)])
  assert.equal(callsOf(calls, 'query')[0].options.cwd, undefined)
})

test('a cwd that is not a directory is an error line per model, with no query', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'context-probe-cwd-'))
  try {
    const file = join(dir, 'file')
    writeFileSync(file, '')
    for (const cwd of [join(dir, 'gone'), file]) {
      const { code, lines, calls } = await runProbe(request(['a', 'b'], { cwd }), { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1000, b: 2000 }) })
      assert.equal(code, 0, cwd)
      assert.deepEqual(lines, ['a', 'b'].map((model) => ({ type: '_puppeteer_context_window', model, error: 'cwd is not a directory' })), cwd)
      assert.equal(callsOf(calls, 'query').length, 0, cwd)
    }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('PUPPETEER_CLAUDE_PATH reaches the SDK as the CLI path', async () => {
  const { calls } = await runProbe(request(['a']), { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1000 }), PUPPETEER_CLAUDE_PATH: '/opt/claude' })
  assert.equal(callsOf(calls, 'query')[0].options.pathToClaudeCodeExecutable, '/opt/claude')
  // A user-picked CLI whose version cannot be read gets the command line, which every CLI reads.
  assert.equal(callsOf(calls, 'query')[0].options.settingsDelivery, 'argv')
})

test('a model that throws or times out is an error line; the next ones are still probed', async () => {
  const answers = { a: 'throw', b: 'hang', c: 300000 }
  const { code, lines, calls } = await runProbe(request(['a', 'b', 'c']), { MOCK_CONTEXT_PROBE: JSON.stringify(answers), PUPPETEER_CONTEXT_PROBE_MS: '200' })
  assert.equal(code, 0)
  assert.deepEqual(lines, [
    { type: '_puppeteer_context_window', model: 'a', error: 'mock context failed' },
    { type: '_puppeteer_context_window', model: 'b', error: 'no answer within 200 ms' },
    window('c', 300000),
  ])
  assert.equal(callsOf(calls, 'close').length, 3)
})

test('a maxTokens that is not a positive safe integer is an error line without a number', async () => {
  const bad = { m0: { model: 'x' }, m1: 0, m2: -5, m3: 1.5, m4: '400000', m5: 2 ** 53, m6: null }
  const models = Object.keys(bad)
  const { code, lines } = await runProbe(request(models), { MOCK_CONTEXT_PROBE: JSON.stringify(bad) })
  assert.equal(code, 0)
  assert.deepEqual(lines.map((l) => l.model), models)
  for (const line of lines) {
    assert.deepEqual(Object.keys(line).sort(), ['error', 'model', 'type'], JSON.stringify(line))
    assert.equal(line.error, 'no positive maxTokens in the answer')
  }
})

test('a malformed request is one request error line and exit 2', async () => {
  const cases = {
    'not json': 'hello\n',
    'wrong type': JSON.stringify({ type: 'other', models: ['a'] }) + '\n',
    'no models': JSON.stringify({ type: 'context_probe' }) + '\n',
    'empty models': request([]),
    'nine models': request(['1', '2', '3', '4', '5', '6', '7', '8', '9']),
    'model not a string': request(['a', 7]),
    'empty model': request(['']),
    'model too long': request(['m'.repeat(201)]),
    'relative cwd': request(['a'], { cwd: 'rel/dir' }),
    'no line at all': '',
  }
  for (const [name, input] of Object.entries(cases)) {
    const { code, lines, calls } = await runProbe(input, { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1 }) })
    assert.equal(code, 2, name)
    assert.equal(lines.length, 1, name)
    assert.equal(lines[0].type, '_puppeteer_context_window_error', name)
    assert.equal(typeof lines[0].error, 'string', name)
    assert.ok(lines[0].error.length > 0, name)
    assert.equal(callsOf(calls, 'query').length, 0, name)
  }
})

test('eight models, the limit, are accepted', async () => {
  const models = ['1', '2', '3', '4', '5', '6', '7', '8']
  const { code, lines } = await runProbe(request(models), { MOCK_CONTEXT_PROBE: JSON.stringify(Object.fromEntries(models.map((m) => [m, 100]))) })
  assert.equal(code, 0)
  assert.deepEqual(lines.map((l) => l.maxTokens), models.map(() => 100))
})

test('the process exits even when the SDK close hangs', async () => {
  const { code, lines, ms } = await runProbe(request(['a', 'b']), { MOCK_CONTEXT_PROBE: JSON.stringify({ a: 1000, b: 2000 }), MOCK_CLOSE_HANG: '1' })
  assert.equal(code, 0)
  assert.deepEqual(lines, [window('a', 1000), window('b', 2000)])
  assert.ok(ms < 5000, `took ${ms} ms`)
})

let failed = 0
for (const t of tests) {
  try {
    await t.fn()
    console.log(`ok   ${t.name}`)
  } catch (err) {
    failed++
    console.log(`FAIL ${t.name}\n${err.stack}`)
  }
}
console.log(failed ? `${failed} of ${tests.length} failed` : `all ${tests.length} passed`)
process.exit(failed ? 1 : 0)
