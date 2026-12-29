#!/usr/bin/env node
// Deterministic tests of the usage and context-usage captures (captureUsage,
// captureContext in main.mjs): the sidecar runs on the mock SDK, scenario
// `capture-hold`, where the CLI holds each request until the test lets it answer
// or fail. PUPPETEER_SIDECAR_CAPTURE_MS shortens the 8 s request timeout. No
// CLI, no network.
//
// Run: node test-usage-capture.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))
const CAPTURE_MS = 500

// One sidecar run, driven by turn:
//   turn 0  init asked usage #1, this result asks context #1; both held until
//           they time out, then the prompt `wait` (nothing settles)
//   turn 1  its result is a capture trigger while #1s are still pending;
//           prompt `reject`: the #1s fail, late
//   turn 2  trigger again; prompt `resolve`: what is pending answers in time
//   turn 3  trigger again; the input closes, the mock fails what is held.
function runScript() {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      {
        cwd: here,
        env: { ...process.env, MOCK_SCENARIO: 'capture-hold', PUPPETEER_SIDECAR_CAPTURE_MS: String(CAPTURE_MS) },
        stdio: ['pipe', 'pipe', 'inherit'],
      },
    )
    const messages = []
    const say = (text) => child.stdin.write(JSON.stringify({ type: 'prompt', text }) + '\n')
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`sidecar did not exit in time. Saw: ${messages.map((m) => m.type).join(', ')}`))
    }, 20_000)
    const onMessage = (msg) => {
      if (msg.type === '_puppeteer_ready') say('go')
      if (msg.type !== 'result') return
      if (msg.mock_turn === 0) {
        const wait = setInterval(() => {
          if (timedOut(messages, 'usage').length && timedOut(messages, 'context usage').length) {
            clearInterval(wait)
            say('wait')
          }
        }, 20)
      }
      if (msg.mock_turn === 1) say('reject')
      if (msg.mock_turn === 2) say('resolve')
      if (msg.mock_turn === 3) child.stdin.end()
    }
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
        onMessage(msg)
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({ messages, code })
    })
  })
}

let script
const run = () => (script ??= runScript())
const of = (messages, type) => messages.filter((m) => m.type === type)
const timedOut = (messages, what) =>
  messages.filter((m) => m.type === '_puppeteer_log' && m.level === 'debug' && m.text === `${what} capture skipped: Error: ${what} request timed out`)
// How many `method` requests the CLI had got when each turn's result left it,
// then at the end.
async function requestsSeen(method) {
  const { messages } = await run()
  const lists = [...of(messages, 'result'), ...of(messages, 'mock_calls')].map((m) => m.mock_calls)
  return lists.map((calls) => calls.filter((c) => c.method === method).length)
}

const tests = {
  async 'usage requests skip the transcript scan; context requests are unchanged'() {
    const { messages } = await run()
    const calls = of(messages, 'mock_calls')[0].mock_calls
    assert.ok(calls.some((c) => c.method === 'usage'))
    for (const c of calls) {
      assert.deepEqual(c.options, c.method === 'usage' ? { skipBehaviors: true } : { detail: 'summary' }, c.method)
    }
  },

  async 'a timed-out usage request holds single-flight until the CLI answers or fails'() {
    const { messages } = await run()
    assert.equal(timedOut(messages, 'usage').length, 1, 'the timeout is still logged')
    // turn 1: still pending, no second request; turn 2's trigger after the late
    // failure asks again; turn 3's trigger after the answer asks again.
    assert.deepEqual(await requestsSeen('usage'), [1, 1, 1, 2, 3])
    assert.deepEqual(of(messages, '_puppeteer_usage').map((m) => m.usage), [{ mock_usage: true }])
  },

  async 'a timed-out context request holds single-flight until the CLI answers or fails'() {
    const { messages } = await run()
    assert.equal(timedOut(messages, 'context usage').length, 1, 'the timeout is still logged')
    assert.deepEqual(await requestsSeen('context'), [0, 1, 1, 2, 3])
    const usage = of(messages, '_puppeteer_context_usage')
    assert.equal(usage.length, 1)
    assert.equal(usage[0].totalTokens, 65500)
  },

  async 'late failures stay quiet and are not fatal'() {
    const { messages, code } = await run()
    assert.equal(of(messages, '_puppeteer_error').length, 0)
    assert.equal(of(messages, '_puppeteer_closed')[0].code, 0)
    assert.equal(code, 0)
    // Only the requests still raced when the input closed report their failure.
    const failed = of(messages, '_puppeteer_log').filter((m) => /mock query closed/.test(m.text)).map((m) => m.text)
    assert.deepEqual(failed.sort(), ['context usage capture skipped: Error: mock query closed', 'usage capture skipped: Error: mock query closed'])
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
