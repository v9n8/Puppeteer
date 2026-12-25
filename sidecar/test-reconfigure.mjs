#!/usr/bin/env node
// Deterministic tests of the live reconfigure (reconfigure.mjs): a warm session
// switches model, effort and permission mode through the SDK's setters, or
// refuses before any SDK call. No CLI, no network: the Agent SDK is replaced by
// test-fixtures/mock-sdk.mjs (scenario `echo`), whose setters report each call
// on stderr.
//
// Run: node test-reconfigure.mjs   (from the sidecar/ dir)

import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { liveMode, liveModel, noteSession, planReconfigure, reconfigure, switchEcho } from './reconfigure.mjs'
import { withRoutingCeiling } from './routing-hook.mjs'
import { onElicitation } from './elicitation.mjs'

const here = dirname(fileURLToPath(import.meta.url))
// A shell inside a Puppeteer session carries the session's env (fallback model, routing…), which
// the spawned sidecars and the in-process reconfigure would read: start clean.
for (const k of Object.keys(process.env)) if (/^PUPPETEER_|^GIT_CONFIG_(COUNT|PARAMETERS|KEY_\d+|VALUE_\d+)$/.test(k)) delete process.env[k]

// A session started with `options`, then each of `changes` sent once the one
// before was answered. Resolves with the replies and the SDK setter calls.
function session(options, changes, env = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'echo', ...env }, stdio: ['pipe', 'pipe', 'pipe'] },
    )
    const send = (obj) => child.stdin.write(JSON.stringify(obj) + '\n')
    const replies = []
    const calls = []
    // The engine's own lines that reached the app.
    const forwarded = []
    const pending = [...changes]
    const next = () => (pending.length ? send({ type: 'reconfigure', ...pending.shift() }) : child.stdin.end())
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`sidecar did not exit in time; replies: ${JSON.stringify(replies)}`))
    }, 10_000)
    const lines = (stream, onLine) => {
      let buf = ''
      stream.on('data', (chunk) => {
        buf += chunk.toString()
        let i
        while ((i = buf.indexOf('\n')) >= 0) {
          const line = buf.slice(0, i).trim()
          buf = buf.slice(i + 1)
          if (line.startsWith('{')) onLine(JSON.parse(line))
        }
      })
    }
    lines(child.stderr, (m) => { if (m.mock_call) calls.push([m.mock_call, ...m.args]) })
    lines(child.stdout, (msg) => {
      if (msg.type === 'user' || msg.type === 'assistant') forwarded.push(msg.type)
      if (msg.type === '_puppeteer_ready') send({ type: 'prompt', text: 'go', options })
      if (msg.type === 'system' && msg.subtype === 'init') next()
      if (msg.type === '_puppeteer_reconfigured' || msg.type === '_puppeteer_reconfigure_refused') {
        replies.push(msg)
        // Room for what the CLI emits right after a setter.
        setTimeout(next, 200)
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({ replies, calls, code, forwarded })
    })
  })
}

// A live query whose setters record their calls.
function fakeQuery(calls) {
  const q = {}
  for (const name of ['setModel', 'applyFlagSettings', 'setPermissionMode']) q[name] = async (...args) => { calls.push([name, ...args]) }
  return q
}

const THINKING = { type: 'adaptive', display: 'summarized' }

// What the CLI echoes after setModel on a live session.
const switchLine = (model) => ({
  type: 'user', message: { role: 'user', content: `<local-command-stdout>Set model to ${model}</local-command-stdout>` },
  session_id: 'mock-session', parent_tool_use_id: null, uuid: 'u1', isReplay: true,
})

const tests = {
  async 'a model switch calls setModel once and says so'() {
    const { replies, calls, code } = await session({ model: 'opus' }, [{ model: 'sonnet' }])
    assert.equal(code, 0)
    assert.deepEqual(calls, [['setModel', 'sonnet']])
    assert.deepEqual(replies, [{ type: '_puppeteer_reconfigured', model: 'sonnet' }])
  },

  async 'the echo of a model switch stays in the sidecar, a turn after it does not'() {
    const lines = { setModel: [switchLine('sonnet'), { type: 'assistant', message: { role: 'assistant', content: [] } }] }
    const { replies, forwarded } = await session({ model: 'opus' }, [{ model: 'sonnet' }], { MOCK_SETTER_LINES: JSON.stringify(lines) })
    assert.deepEqual(replies, [{ type: '_puppeteer_reconfigured', model: 'sonnet' }])
    assert.deepEqual(forwarded, ['assistant'])
  },

  async 'the same line after a mode switch goes out'() {
    const lines = { setPermissionMode: [switchLine('sonnet')] }
    const { forwarded } = await session({ model: 'opus' }, [{ permissionMode: 'plan' }], { MOCK_SETTER_LINES: JSON.stringify(lines) })
    assert.deepEqual(forwarded, ['user'])
  },

  async 'only one echo per model switch is kept'() {
    noteSession({ model: 'opus', permissionMode: 'default', thinking: THINKING })
    await reconfigure({ model: 'sonnet' }, fakeQuery([]), () => {})
    const toolResult = { ...switchLine('x'), isReplay: undefined }
    assert.equal(switchEcho(toolResult), false, 'not a replayed line')
    assert.equal(switchEcho(switchLine('sonnet')), true)
    assert.equal(switchEcho(switchLine('sonnet')), false)
  },

  'a model switch where a new process would get the fallback is refused'() {
    process.env.PUPPETEER_FALLBACK_MODEL = 'sonnet'
    try {
      // Spawned on the fallback model: no fallback on the live CLI.
      noteSession({ model: 'sonnet', permissionMode: 'default', thinking: THINKING })
      assert.equal(planReconfigure({ model: 'opus' }).refused, 'the fallback model needs a new process')
      assert.equal(planReconfigure({ permissionMode: 'plan' }).refused, undefined)
      noteSession({ model: 'opus', fallbackModel: 'sonnet', permissionMode: 'default', thinking: THINKING })
      assert.equal(planReconfigure({ model: 'haiku' }).refused, undefined)
    } finally {
      delete process.env.PUPPETEER_FALLBACK_MODEL
    }
  },

  async 'a mode and an effort the model takes are applied with one call each'() {
    const { replies, calls } = await session({ model: 'claude-opus-4-7' }, [{ permissionMode: 'plan' }, { effort: 'high' }])
    assert.deepEqual(calls, [['setPermissionMode', 'plan'], ['applyFlagSettings', { effortLevel: 'high' }]])
    assert.deepEqual(replies, [
      { type: '_puppeteer_reconfigured', permissionMode: 'plan' },
      { type: '_puppeteer_reconfigured', effort: 'high' },
    ])
  },

  async 'an effort the new model does not take is refused before any SDK call'() {
    const { replies, calls } = await session({ model: 'claude-opus-4-7' }, [{ model: 'claude-haiku-4-5', effort: 'high' }])
    assert.deepEqual(calls, [])
    assert.equal(replies.length, 1)
    assert.equal(replies[0].type, '_puppeteer_reconfigure_refused')
    assert.match(replies[0].reason, /effort high is not available on claude-haiku-4-5/)
  },

  async 'a setter that throws refuses the change'() {
    const { replies, calls } = await session({ model: 'opus' }, [{ model: 'sonnet' }], { MOCK_RECONFIGURE_FAIL: 'setModel' })
    assert.deepEqual(calls, [['setModel', 'sonnet']])
    assert.equal(replies[0].type, '_puppeteer_reconfigure_refused')
    assert.match(replies[0].reason, /mock setModel failed/)
  },

  async 'a model switch that turns thinking off is refused before any SDK call'() {
    const { replies, calls } = await session({ model: 'claude-opus-4-6' }, [{ model: 'claude-haiku-4-5' }])
    assert.deepEqual(calls, [])
    assert.deepEqual(replies, [{ type: '_puppeteer_reconfigure_refused', reason: 'thinking would turn off' }])
  },

  'the fallback model or a bypassPermissions crossing needs a new process'() {
    noteSession({ model: 'opus', fallbackModel: 'sonnet', permissionMode: 'default', thinking: THINKING })
    assert.equal(planReconfigure({ model: 'sonnet' }).refused, 'the model is the fallback model')
    assert.equal(planReconfigure({ permissionMode: 'bypassPermissions' }).refused, 'bypassPermissions needs a new process')
    noteSession({ model: 'opus', permissionMode: 'bypassPermissions', thinking: THINKING })
    assert.equal(planReconfigure({ permissionMode: 'plan' }).refused, 'bypassPermissions needs a new process')
  },

  'the asked effort follows a model switch like a new spawn would set it'() {
    // Spawned on a model without effort: the level was left out, still asked;
    // Opus 4.5 takes it (and has no adaptive thinking either).
    noteSession({ model: 'claude-haiku-4-5', permissionMode: 'default' }, 'high')
    assert.deepEqual(planReconfigure({ model: 'claude-opus-4-5' }), { asked: 'high', model: 'claude-opus-4-5', effort: 'high', permissionMode: undefined })
    noteSession({ model: 'claude-opus-4-7', permissionMode: 'default', effort: 'xhigh', thinking: THINKING }, 'xhigh')
    // xhigh is not on Sonnet 4.6: a new process would run it on the default.
    assert.match(planReconfigure({ model: 'claude-sonnet-4-6' }).refused, /effort xhigh/)
  },

  async 'the routing ceiling, canUseTool and elicitations follow the switch'() {
    noteSession({ model: 'haiku', permissionMode: 'default', thinking: THINKING })
    const hooks = withRoutingCeiling({}, liveModel, () => {})
    const clamp = hooks.PreToolUse[0].hooks[0]
    const ask = { tool_input: { model: 'opus' }, tool_use_id: 't1' }
    assert.equal((await clamp(ask)).hookSpecificOutput.updatedInput.model, 'haiku')
    const calls = []
    const sent = []
    await reconfigure({ model: 'sonnet', permissionMode: 'auto' }, fakeQuery(calls), (m) => sent.push(m))
    assert.deepEqual(calls, [['setModel', 'sonnet'], ['setPermissionMode', 'auto']])
    assert.deepEqual(sent, [{ type: '_puppeteer_reconfigured', model: 'sonnet', permissionMode: 'auto' }])
    assert.equal((await clamp(ask)).hookSpecificOutput.updatedInput.model, 'sonnet')
    assert.equal(liveMode(), 'auto')
    // Auto does not ask: a confirmation is declined without a prompt.
    const answer = await onElicitation(liveMode, new Map(), () => {}, () => false)({ serverName: 's', message: 'ok?' })
    assert.deepEqual(answer, { action: 'decline' })
  },

  async 'no live session is refused'() {
    const sent = []
    await reconfigure({ model: 'sonnet' }, null, (m) => sent.push(m))
    assert.deepEqual(sent, [{ type: '_puppeteer_reconfigure_refused', reason: 'no live session' }])
  },
}

let failed = 0
for (const [name, fn] of Object.entries(tests)) {
  try {
    await fn()
    console.log(`ok   ${name}`)
  } catch (e) {
    failed++
    console.log(`FAIL ${name}\n${e.stack}`)
  }
}
if (failed) {
  console.log(`\n${failed} failed`)
  process.exit(1)
}
console.log('\nall reconfigure tests passed')
