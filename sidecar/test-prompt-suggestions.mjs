#!/usr/bin/env node
// UX-104: a chat somebody reads asks the SDK for its suggested next prompt, and
// the sidecar forwards it although it comes after the turn's `result`, once the
// broker has closed the input. A Conductor worker's or an unattended turn
// (PUPPETEER_UNWATCHED) and a side task do not ask; a watched chat that opted
// into verify-on-stop (UX-105) still does, unless the user turned suggestions
// off (AF-06, PUPPETEER_PROMPT_SUGGESTIONS_OFF). No CLI, no network:
// the sidecar runs on the mock SDK (test-fixtures/mock-sdk.mjs, `suggestion`).
//
// Run: node test-prompt-suggestions.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))

// One turn; the input closes on its result, as the broker does. Resolves with every message.
function runTurn(env = {}, options = { permissionMode: 'default' }) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'suggestion', PUPPETEER_SIDECAR_HEARTBEAT_MS: '100', ...env }, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    const messages = []
    const timer = setTimeout(() => { child.kill('SIGKILL'); reject(new Error('sidecar did not exit in time')) }, 10_000)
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
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go', ...(options ? { options } : {}) }) + '\n')
        if (msg.type === 'result') child.stdin.end()
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({ messages, code })
    })
  })
}

const optionsOf = (messages) => messages.find((m) => m.type === 'system' && m.subtype === 'init').mock_options
const indexOf = (messages, type) => messages.findIndex((m) => m.type === type)

const tests = {
  async 'a chat asks for suggestions and gets the one sent after its result'() {
    const { messages, code } = await runTurn()
    assert.equal(optionsOf(messages).promptSuggestions, true)
    const at = indexOf(messages, 'prompt_suggestion')
    assert.ok(at > indexOf(messages, 'result'), 'after the result')
    assert.ok(at < indexOf(messages, '_puppeteer_closed'), 'before the session closes')
    assert.equal(messages[at].suggestion, 'And the next step?')
    assert.equal(code, 0)
  },

  async 'a resumed chat asks too (its first prompt has no options)'() {
    const { messages } = await runTurn({ PUPPETEER_RESUME_SESSION: 'sess-1' }, null)
    assert.equal(optionsOf(messages).resume, 'sess-1')
    assert.equal(optionsOf(messages).promptSuggestions, true)
  },

  async 'a watched chat with verify-on-stop on still asks (UX-105)'() {
    const { messages } = await runTurn({ PUPPETEER_VERIFY_ON_STOP: '1', PUPPETEER_UNWATCHED: '' })
    assert.equal(optionsOf(messages).promptSuggestions, true)
    assert.ok(indexOf(messages, 'prompt_suggestion') > indexOf(messages, 'result'))
  },

  async 'a watched chat with suggestions turned off does not ask (AF-06)'() {
    const { messages } = await runTurn({ PUPPETEER_PROMPT_SUGGESTIONS_OFF: '1', PUPPETEER_UNWATCHED: '' })
    assert.equal(optionsOf(messages).promptSuggestions, undefined)
    assert.equal(indexOf(messages, 'prompt_suggestion'), -1)
    const on = await runTurn({ PUPPETEER_PROMPT_SUGGESTIONS_OFF: '', PUPPETEER_UNWATCHED: '' })
    assert.equal(optionsOf(on.messages).promptSuggestions, true, 'only "1" turns it off')
  },

  async 'a worker or unattended turn, and a side task, do not ask'() {
    for (const [env, options] of [
      [{ PUPPETEER_UNWATCHED: '1', PUPPETEER_VERIFY_ON_STOP: '1' }, undefined],
      [{}, { permissionMode: 'default', noTools: true }],
    ]) {
      const { messages } = await runTurn(env, options)
      assert.equal(optionsOf(messages).promptSuggestions, undefined, JSON.stringify({ env, options }))
      assert.equal(indexOf(messages, 'prompt_suggestion'), -1)
    }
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
