#!/usr/bin/env node
// Tests of the sub-agent routing hook (routing-hook.mjs) with the list of the
// aliases a sub-agent may run (PUPPETEER_ROUTING_ACTIVE), and of its wiring in
// main.mjs. No CLI, no network: the wiring runs the sidecar on the mock SDK
// (test-fixtures/mock-sdk.mjs, scenario `agent-calls`). The ceiling alone is
// tested in test-mocked.mjs.
//
// Run: node test-routing-hook.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { ACTIVE_ENV, activeFrom, clampModel, routeModel, withRoutingCeiling } from './routing-hook.mjs'

const here = dirname(fileURLToPath(import.meta.url))

// The PreToolUse hook the wrapper adds, and what it sent to the broker.
function hookWith(sessionModel, active) {
  const sent = []
  const hooks = withRoutingCeiling(undefined, sessionModel, (m) => sent.push(m), active)
  return { run: hooks.PreToolUse.at(-1).hooks[0], sent }
}

// Start the sidecar on the mock SDK with `calls` as the turn's Agent inputs;
// resolves with the hook outputs and the clamps it reported.
function agentCalls(model, calls, env) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      {
        cwd: here,
        env: { ...process.env, MOCK_SCENARIO: 'agent-calls', PUPPETEER_SIDECAR_HEARTBEAT_MS: '100', MOCK_AGENT_CALLS: JSON.stringify(calls), ...env },
        stdio: ['pipe', 'pipe', 'inherit'],
      },
    )
    const out = { pre: undefined, clamps: [] }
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
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go', options: { permissionMode: 'bypassPermissions', model } }) + '\n')
        if (msg.type === '_puppeteer_routing_clamp') out.clamps.push(msg)
        if (msg.type === 'result') {
          out.pre = msg.mock_pre
          child.stdin.end()
        }
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      if (code !== 0) reject(new Error(`sidecar exited ${code}`))
      else resolve(out)
    })
  })
}

const tests = {
  'an alias that is off moves to the nearest one on'() {
    assert.equal(routeModel('haiku', 'opus', ['sonnet', 'opus']), 'sonnet')
    assert.equal(routeModel('sonnet', 'opus', ['haiku', 'opus']), 'opus', 'a tie goes up')
    assert.equal(routeModel('fable', 'opus', ['haiku', 'sonnet', 'opus']), 'opus', 'Fable off: the nearest is Opus')
    assert.equal(routeModel('fable', 'opus', ['haiku', 'sonnet', 'opus', 'fable']), undefined, 'Fable on: within an Opus ceiling')
    assert.equal(routeModel('fable', undefined, ['haiku', 'sonnet']), 'sonnet', 'no ceiling known: the highest on')
    assert.equal(routeModel(' Sonnet ', 'opus', ['sonnet']), undefined, 'on: left as asked')
    assert.equal(routeModel(undefined, 'opus', ['sonnet']), undefined, 'no model asked: the CLI decides')
    assert.equal(routeModel('inherit', 'opus', ['sonnet']), undefined)
  },

  'an alias that is off keeps its family when the session runs an id of it'() {
    assert.equal(routeModel('sonnet', 'claude-sonnet-4-5', ['haiku', 'opus']), null)
    assert.equal(routeModel('opus', 'claude-opus-4-8', ['haiku', 'sonnet']), null)
    // Lowered to the session's family first, then kept in it.
    assert.equal(routeModel('opus', 'claude-sonnet-4-5', ['haiku', 'opus']), null)
    // Fable is not Opus: a Fable session does not keep an Opus call.
    assert.equal(routeModel('opus', 'claude-fable-5-2', ['haiku', 'sonnet']), 'sonnet')
    // A session on the alias itself runs the same off id: it moves.
    assert.equal(routeModel('sonnet', 'sonnet', ['haiku', 'opus']), 'haiku')
  },

  'the ceiling still holds'() {
    // Lowered to sonnet, sonnet is off, opus is above the ceiling: haiku.
    assert.equal(routeModel('opus', 'sonnet', ['haiku', 'opus']), 'haiku')
    // Nothing on at or below the ceiling: the model is removed.
    assert.equal(routeModel('sonnet', 'haiku', ['sonnet']), null)
    assert.equal(routeModel('opus', 'claude-sonnet-5-5', ['sonnet', 'opus']), 'sonnet', 'lowered as before')
  },

  'no env: the ceiling alone, as before'() {
    assert.equal(activeFrom({}), undefined)
    assert.equal(activeFrom({ [ACTIVE_ENV]: '' }), undefined)
    assert.deepEqual(activeFrom({ [ACTIVE_ENV]: '["sonnet"]' }), ['sonnet'])
    assert.deepEqual(activeFrom({ [ACTIVE_ENV]: '[]' }), [])
    const errors = []
    const error = console.error
    console.error = (line) => errors.push(line)
    try {
      for (const bad of ['{', '"sonnet"', '[1]']) assert.equal(activeFrom({ [ACTIVE_ENV]: bad }), undefined, bad)
    } finally {
      console.error = error
    }
    assert.equal(errors.length, 3)
    for (const [requested, session] of [['OPUS', 'sonnet'], ['inherit', 'haiku'], ['opus', 'opus[1m]'], [undefined, 'haiku'], ['opus', 'sonnet'], ['claude-sonnet-5-5', 'claude-haiku-5-5']]) {
      assert.equal(routeModel(requested, session, undefined), clampModel(requested, session), `${requested} in ${session}`)
    }
  },

  async 'an alias on an off id runs the session model when nothing else fits'() {
    // `haiku` points at an id that is off; the session runs the older Haiku.
    assert.equal(routeModel('haiku', 'claude-haiku-4-5-20251001', ['sonnet', 'opus']), null)
    const { run, sent } = hookWith('claude-haiku-4-5-20251001', ['sonnet', 'opus'])
    const input = { subagent_type: 'general-purpose', prompt: 'p', model: 'haiku', effort: 'low' }
    const out = await run({ hook_event_name: 'PreToolUse', tool_name: 'Agent', tool_input: input, tool_use_id: 'toolu_1' })
    assert.deepEqual(out, { hookSpecificOutput: { hookEventName: 'PreToolUse', updatedInput: { subagent_type: 'general-purpose', prompt: 'p', effort: 'low' } } })
    assert.deepEqual(sent, [{ type: '_puppeteer_routing_clamp', tool_use_id: 'toolu_1', from: 'haiku', to: 'inherit' }])
    // A call the list allows is left as asked, and nothing is reported.
    const allowed = hookWith('opus', ['sonnet', 'opus'])
    assert.deepEqual(await allowed.run({ tool_input: { model: 'sonnet' }, tool_use_id: 'toolu_2' }), {})
    assert.deepEqual(allowed.sent, [])
  },

  async 'the env reaches the hook through main.mjs'() {
    const asked = { subagent_type: 'general-purpose', description: '[search] x', prompt: 'p', model: 'haiku' }
    const env = { PUPPETEER_ROUTING_CEILING: '1', [ACTIVE_ENV]: '["sonnet","opus"]' }
    const { pre, clamps } = await agentCalls('opus', [asked, { ...asked, model: 'sonnet' }], env)
    assert.deepEqual(pre[0], { hookSpecificOutput: { hookEventName: 'PreToolUse', updatedInput: { ...asked, model: 'sonnet' } } })
    assert.deepEqual(pre[1], {})
    assert.deepEqual(clamps, [{ type: '_puppeteer_routing_clamp', tool_use_id: 'toolu_0', from: 'haiku', to: 'sonnet' }])
    // Without the ceiling env there is no hook, whatever the list says.
    const off = await agentCalls('opus', [asked], { [ACTIVE_ENV]: '["sonnet","opus"]', PUPPETEER_ROUTING_CEILING: '' })
    assert.deepEqual([off.pre, off.clamps], [[], []])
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
