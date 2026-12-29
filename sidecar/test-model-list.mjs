#!/usr/bin/env node
// Deterministic tests of the Claude model list (model-list.mjs): what it prints for
// each row the CLI offers, and that nothing else of a row gets out. No CLI, no
// network: the Agent SDK is replaced by test-fixtures/mock-sdk.mjs.
//
// Run: node test-model-list.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { modelLine } from './model-list.mjs'

const here = dirname(fileURLToPath(import.meta.url))

// Run the model list on the mock SDK; resolves with its stdout lines and exit code.
function runList(env, args = []) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'model-list.mjs'), ...args],
      { cwd: here, env: { ...process.env, CLAUDE_CONFIG_DIR: join(tmpdir(), 'model-list-no-config'), ...env }, stdio: ['ignore', 'pipe', 'inherit'] },
    )
    let out = ''
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`model list did not exit in time. Saw: ${out}`))
    }, 10_000)
    child.stdout.on('data', (chunk) => { out += chunk.toString() })
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({ code, raw: out, lines: out.split('\n').filter(Boolean).map((l) => JSON.parse(l)) })
    })
  })
}

// What the CLI offers (SDK `ModelInfo` shape), with fields the list must drop.
const ROWS = [
  { value: 'default', displayName: 'Default (recommended)', description: 'SECRET-DESCRIPTION', supportedEffortLevels: ['low'] },
  { value: 'opus', resolvedModel: 'claude-opus-5-5', displayName: 'Opus 5.5', description: 'SECRET-DESCRIPTION', supportsFastMode: true },
  { value: 'claude-haiku-4-5-20251001', displayName: 'Haiku 4.5', description: 'x' },
  { value: 'bad\nid', displayName: 'Bad\u0007name' },
  { displayName: 'no value' },
]

const tests = []
const test = (name, fn) => tests.push({ name, fn })

test('prints value, resolved id and name per row, then done', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'model-list-'))
  const optionsFile = join(dir, 'options.json')
  try {
    const { code, lines, raw } = await runList({ MOCK_SUPPORTED_MODELS: JSON.stringify(ROWS), MOCK_OPTIONS_FILE: optionsFile }, [dir])
    assert.equal(code, 0)
    assert.deepEqual(lines, [
      { type: 'model', value: 'default', resolved: null, name: 'Default (recommended)' },
      { type: 'model', value: 'opus', resolved: 'claude-opus-5-5', name: 'Opus 5.5' },
      { type: 'model', value: 'claude-haiku-4-5-20251001', resolved: null, name: 'Haiku 4.5' },
      { type: 'model', value: 'bad id', resolved: null, name: 'Bad name' },
      { type: 'done', count: 4 },
    ])
    assert.ok(!raw.includes('SECRET-'), raw)
    // No settings source, nothing persisted, the cwd is the argument; no CLI path unless set.
    const options = JSON.parse(readFileSync(optionsFile, 'utf8'))
    assert.equal(options.cwd, dir)
    assert.equal(options.persistSession, false)
    assert.deepEqual(options.settingSources, [])
    assert.equal(options.pathToClaudeCodeExecutable, undefined)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('a custom CLI path reaches the SDK like in a run', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'model-list-'))
  const optionsFile = join(dir, 'options.json')
  try {
    const { code } = await runList({ MOCK_SUPPORTED_MODELS: '[]', MOCK_OPTIONS_FILE: optionsFile, PUPPETEER_CLAUDE_PATH: '/opt/claude' }, [dir])
    assert.equal(code, 0)
    assert.equal(JSON.parse(readFileSync(optionsFile, 'utf8')).pathToClaudeCodeExecutable, '/opt/claude')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('a failing list call is one error line and exit 1', async () => {
  const { code, lines } = await runList({ MOCK_SUPPORTED_MODELS: 'fail' })
  assert.equal(code, 1)
  assert.deepEqual(lines, [{ type: 'error', error: 'mock model list failed' }])
})

test('no answer in time is one error line and exit 1', async () => {
  const { code, lines } = await runList({ MOCK_SUPPORTED_MODELS: 'hang', PUPPETEER_MODEL_LIST_TIMEOUT_MS: '100' })
  assert.equal(code, 1)
  assert.deepEqual(lines, [{ type: 'error', error: 'no answer within 100 ms' }])
})

test('modelLine caps long text and keeps only its three fields', () => {
  const line = modelLine({ value: 'v'.repeat(500), resolvedModel: 7, displayName: 'n', description: 'd' })
  assert.deepEqual(Object.keys(line), ['type', 'value', 'resolved', 'name'])
  assert.equal(line.value.length, 200)
  assert.equal(line.resolved, null)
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
