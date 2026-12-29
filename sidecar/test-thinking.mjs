#!/usr/bin/env node
// Deterministic tests of the thinking options (thinking-options.mjs): a Claude run
// asks for summarized thinking, so its thinking blocks carry text. No CLI, no
// network: the Agent SDK is replaced by test-fixtures/mock-sdk.mjs (scenario `echo`).
//
// Run: node test-thinking.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { applyThinking, supportsAdaptiveThinking } from './thinking-options.mjs'

const here = dirname(fileURLToPath(import.meta.url))

// Spawn the sidecar on the mock SDK; `onMessage(msg, ctl)` drives it. Resolves
// with every message once the process exits (rejects on a hang).
function runSidecar(scenario, onMessage, extraEnv = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: scenario, ...extraEnv }, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    const messages = []
    const ctl = {
      send: (obj) => child.stdin.write(JSON.stringify(obj) + '\n'),
      closeInput: () => child.stdin.end(),
    }
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`[${scenario}] sidecar did not exit in time. Saw: ${messages.map((m) => m.type).join(', ')}`))
    }, 10_000)
    let buf = ''
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString()
      let i
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i)
        buf = buf.slice(i + 1)
        if (!line.trim()) continue
        const msg = JSON.parse(line)
        messages.push(msg)
        onMessage(msg, ctl)
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({ messages, code })
    })
  })
}

// The options that reached the SDK for one prompt with `options`.
async function initOptions(options, env = {}) {
  const { messages, code } = await runSidecar('echo', (msg, ctl) => {
    if (msg.type === '_puppeteer_ready') ctl.send({ type: 'prompt', text: 'go', options })
    if (msg.type === 'system' && msg.subtype === 'init') ctl.closeInput()
  }, env)
  assert.equal(code, 0)
  return messages.find((m) => m.type === 'system' && m.subtype === 'init').mock_options
}

const SUMMARIZED = { type: 'adaptive', display: 'summarized' }

const tests = {
  'adaptive thinking: newer models, aliases and the default take it'() {
    for (const m of ['claude-opus-5-5', 'claude-sonnet-4-6', 'claude-opus-4-6', 'sonnet', '']) {
      assert.equal(supportsAdaptiveThinking(m), true, m)
    }
    for (const m of ['claude-haiku-4-5', 'claude-opus-4-5', 'claude-sonnet-4-5', 'claude-opus-4-1', 'claude-3-7-sonnet']) {
      assert.equal(supportsAdaptiveThinking(m), false, m)
    }
  },

  'an older model gets the summaries setting but no thinking type'() {
    const options = { model: 'claude-haiku-4-5', settings: { pluginConfigs: { a: 1 } }, effort: 'high' }
    applyThinking(options, {}, (m) => m)
    assert.equal(options.thinking, undefined)
    assert.deepEqual(options, { model: 'claude-haiku-4-5', settings: { pluginConfigs: { a: 1 }, showThinkingSummaries: true }, effort: 'high' })
  },

  'a side task is left untouched'() {
    const options = { model: 'claude-opus-5-5' }
    applyThinking(options, { noTools: true }, (m) => m)
    assert.deepEqual(options, { model: 'claude-opus-5-5' })
  },

  async 'a regular run asks for summarized thinking'() {
    const options = await initOptions({ permissionMode: 'default', model: 'claude-opus-5-5' })
    assert.deepEqual(options.thinking, SUMMARIZED)
    assert.equal(options.settings.showThinkingSummaries, true)
    // Engine default model: the CLI picks it, adaptive applies.
    assert.deepEqual((await initOptions({ permissionMode: 'default' })).thinking, SUMMARIZED)
  },

  async 'a side task (noTools) gets no thinking options'() {
    const options = await initOptions({ permissionMode: 'default', noTools: true })
    assert.equal(options.thinking, undefined)
    assert.equal(options.settings, undefined)
  },

  async 'the AGENTS.md switch and the summaries setting live side by side'() {
    const dir = mkdtempSync(join(tmpdir(), 'thinking-agents-md-'))
    try {
      writeFileSync(join(dir, 'AGENTS.md'), '<!-- puppeteer:rules:x START -->\nrule\n<!-- puppeteer:rules:x END -->\n')
      const options = await initOptions({ permissionMode: 'default', cwd: dir })
      assert.deepEqual(options.settings.pluginConfigs['agents-md@builtin'], { options: { instructionFiles: 'claude-md' } })
      assert.equal(options.settings.showThinkingSummaries, true)
      assert.deepEqual(options.thinking, SUMMARIZED)
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },

  async 'a model from the broker without adaptive thinking runs without a thinking type'() {
    const options = await initOptions({ permissionMode: 'default' }, { PUPPETEER_MODEL: 'claude-haiku-4-5' })
    assert.equal(options.model, 'claude-haiku-4-5')
    assert.equal(options.thinking, undefined)
    assert.equal(options.settings.showThinkingSummaries, true)
  },

  async 'a fallback model without adaptive thinking drops the thinking type for both'() {
    const env = { PUPPETEER_FALLBACK_MODEL: 'claude-haiku-4-5-20251001' }
    const options = await initOptions({ permissionMode: 'default', model: 'claude-opus-5-5' }, env)
    assert.equal(options.fallbackModel, 'claude-haiku-4-5-20251001')
    assert.equal(options.thinking, undefined)
    assert.equal(options.settings.showThinkingSummaries, true)
    // A fallback that takes it keeps the adaptive request.
    const both = await initOptions({ permissionMode: 'default', model: 'claude-opus-5-5' }, { PUPPETEER_FALLBACK_MODEL: 'sonnet' })
    assert.deepEqual(both.thinking, SUMMARIZED)
  },
}

let failed = 0
for (const [name, fn] of Object.entries(tests)) {
  try {
    await fn()
    console.log(`ok   ${name}`)
  } catch (e) {
    failed++
    console.log(`FAIL ${name}\n     ${e.message}`)
  }
}
console.log(failed ? `\n${failed} failed` : `\nall ${Object.keys(tests).length} passed`)
process.exit(failed ? 1 : 0)
