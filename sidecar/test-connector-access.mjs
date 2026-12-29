#!/usr/bin/env node
// Deterministic tests of a claude.ai connector at `read` access
// (connector-access.mjs): its tools run only when the session's own
// `mcpServerStatus()` marks them read-only. No CLI, no network, no path: the
// Agent SDK is replaced by test-fixtures/mock-sdk.mjs (scenario `mcp-calls`).
//
// Run: node test-connector-access.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { applyConnectorAccess, readOnlyVerdict, takeConnectorAccess, CONNECTOR_CHECK_MS, RUN_ACCESS_KEY } from './connector-access.mjs'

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
    }, 20_000)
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

const SLACK = 'claude_ai_Slack'
const DRIVE = 'claude_ai_Drive'
const READ_SERVERS = new Set([SLACK])
const slackServer = { name: SLACK, source: 'dynamic' }
const READ_TOOL = `mcp__${SLACK}__slack_read_channel`
const SEND_TOOL = `mcp__${SLACK}__slack_send_message`

// What the session's `mcpServerStatus()` answers for Slack, connected.
const slackStatus = (tools) => [{ name: SLACK, status: 'connected', source: 'dynamic', tools }]
const SLACK_TOOLS = [
  { name: 'slack_read_channel', annotations: { readOnly: true } },
  { name: 'slack_send_message', annotations: { readOnly: false, destructive: false } },
]

// `promise`, or a failure once `ms` passed (a verdict that never settles is a bug).
function within(promise, ms = 3_000) {
  let timer
  const late = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`no verdict after ${ms} ms`)), ms) })
  return Promise.race([promise, late]).finally(() => clearTimeout(timer))
}

// A verdict on `tool` with a fixed status answer; counts the status calls.
async function verdictWith(tool, answer, opts = {}) {
  let calls = 0
  const status = async () => {
    calls++
    if (answer instanceof Error) throw answer
    return answer
  }
  const reason = await within(readOnlyVerdict(tool, slackServer, READ_SERVERS, status, { waitMs: 300, pollMs: 20, ...opts }))
  return { reason, calls }
}

const toolOf = (name, annotations) => (annotations === undefined ? { name } : { name, annotations })

// One sidecar session on the `mcp-calls` scenario; permission prompts are answered "allow".
async function session(options, calls, env = {}) {
  const { messages, code } = await runSidecar('mcp-calls', (msg, ctl) => {
    if (msg.type === '_puppeteer_ready') ctl.send({ type: 'prompt', text: 'go', options })
    if (msg.type === '_puppeteer_permission_request') ctl.send({ type: 'permission_response', requestId: msg.requestId, decision: 'allow' })
    if (msg.type === 'result') ctl.closeInput()
  }, { MOCK_MCP_CALLS: JSON.stringify(calls), ...env })
  assert.equal(code, 0)
  const init = messages.find((m) => m.type === 'system' && m.subtype === 'init')
  return { options: init.mock_options, calls: of(messages, 'result')[0].mock_calls }
}
const of = (messages, type) => messages.filter((m) => m.type === type)

const RUN_MAP = {
  [SLACK]: { type: 'claudeai-proxy', url: 'https://mcp/s', id: 's', [RUN_ACCESS_KEY]: 'read' },
  [DRIVE]: { type: 'claudeai-proxy', url: 'https://mcp/d', id: 'd' },
  pms: { type: 'stdio', command: 'pms-server' },
}
const SDK_MAP = {
  [SLACK]: { type: 'claudeai-proxy', url: 'https://mcp/s', id: 's' },
  [DRIVE]: { type: 'claudeai-proxy', url: 'https://mcp/d', id: 'd' },
  pms: { type: 'stdio', command: 'pms-server' },
}
const CALLS = [
  { tool: READ_TOOL, server: slackServer },
  { tool: SEND_TOOL, server: slackServer },
  { tool: `mcp__${DRIVE}__drive_delete`, server: { name: DRIVE, source: 'dynamic' } },
  { tool: 'mcp__pms__create', server: { name: 'pms', source: 'dynamic' } },
]
const OK_STATUS = { MOCK_MCP_STATUS: JSON.stringify(slackStatus(SLACK_TOOLS)) }

// Spawned sessions shared by several cases (each spawn costs a Node start).
const memo = new Map()
const once = (key, make) => {
  if (!memo.has(key)) memo.set(key, make())
  return memo.get(key)
}
const bypassRun = () => once('bypass', () => session({ permissionMode: 'bypassPermissions', mcpServers: RUN_MAP }, CALLS, OK_STATUS))
const failRun = () => once('fail', () => session({ permissionMode: 'bypassPermissions', mcpServers: RUN_MAP }, CALLS, { MOCK_MCP_STATUS: 'fail' }))

const tests = {
  'takeConnectorAccess: strips the key, read → readServers, full → not'() {
    const { servers, readServers } = takeConnectorAccess({ ...RUN_MAP, [DRIVE]: { ...RUN_MAP[DRIVE], [RUN_ACCESS_KEY]: 'full' } })
    assert.deepEqual(servers, SDK_MAP)
    assert.deepEqual([...readServers], [SLACK])
    assert.equal(RUN_MAP[SLACK][RUN_ACCESS_KEY], 'read', 'the input map is not changed')
  },

  'takeConnectorAccess: unknown value → read'() {
    for (const access of ['Read', 'none', '', 1, null, true]) {
      const { servers, readServers } = takeConnectorAccess({ x: { type: 'claudeai-proxy', [RUN_ACCESS_KEY]: access } })
      assert.deepEqual([...readServers], ['x'], String(access))
      assert.deepEqual(servers, { x: { type: 'claudeai-proxy' } })
    }
  },

  'takeConnectorAccess: no key or no map → same entries, nothing read'() {
    const { servers, readServers } = takeConnectorAccess(SDK_MAP)
    assert.equal(JSON.stringify(servers), JSON.stringify(SDK_MAP))
    assert.equal(readServers.size, 0)
    for (const none of [undefined, null, 'x']) {
      const out = takeConnectorAccess(none)
      assert.equal(out.servers, none)
      assert.equal(out.readServers.size, 0)
    }
  },

  async 'verdict: readOnly → allow'() {
    const { reason, calls } = await verdictWith(READ_TOOL, slackStatus(SLACK_TOOLS))
    assert.equal(reason, null)
    assert.equal(calls, 1)
  },

  async 'verdict: readOnly false → deny'() {
    const { reason } = await verdictWith(SEND_TOOL, slackStatus(SLACK_TOOLS))
    assert.match(reason, /only read-only tools of the claude\.ai connector "claude_ai_Slack"/)
    assert.match(reason, /MCP settings/)
  },

  async 'verdict: no annotations → deny'() {
    const { reason } = await verdictWith(READ_TOOL, slackStatus([toolOf('slack_read_channel')]))
    assert.match(reason, /not marked read-only/)
  },

  async 'verdict: readOnly missing → deny'() {
    const { reason } = await verdictWith(READ_TOOL, slackStatus([toolOf('slack_read_channel', { destructive: false })]))
    assert.match(reason, /not marked read-only/)
  },

  async 'verdict: readOnly + destructive → deny'() {
    const { reason } = await verdictWith(READ_TOOL, slackStatus([toolOf('slack_read_channel', { readOnly: true, destructive: true })]))
    assert.match(reason, /not marked read-only/)
  },

  async 'verdict: tool not in the list → deny'() {
    const { reason } = await verdictWith(`mcp__${SLACK}__slack_new_tool`, slackStatus(SLACK_TOOLS))
    assert.match(reason, /not marked read-only/)
  },

  async 'verdict: one of two same-named tools not read-only → deny'() {
    const tools = [toolOf('slack.read', { readOnly: true }), toolOf('slack_read', { readOnly: false })]
    const { reason } = await verdictWith(`mcp__${SLACK}__slack_read`, slackStatus(tools))
    assert.match(reason, /not marked read-only/)
    // The CLI spells `slack.read` as `slack_read` in the tool name: alone, it matches.
    const alone = await verdictWith(`mcp__${SLACK}__slack_read`, slackStatus([tools[0]]))
    assert.equal(alone.reason, null)
  },

  async 'verdict: status throws → deny with reason'() {
    const { reason } = await verdictWith(READ_TOOL, new Error('boom'))
    assert.match(reason, /could not check that this tool of the claude\.ai connector "claude_ai_Slack" is read-only/)
  },

  async 'verdict: status does not answer in time → deny'() {
    const started = Date.now()
    const reason = await within(readOnlyVerdict(READ_TOOL, slackServer, READ_SERVERS, () => new Promise(() => {}), { waitMs: 200, pollMs: 20 }))
    assert.match(reason, /could not check/)
    assert.ok(Date.now() - started < 1_000, `gave up after ${Date.now() - started} ms`)
  },

  async 'verdict: failed → deny at once'() {
    const { reason, calls } = await verdictWith(READ_TOOL, [{ name: SLACK, status: 'failed' }])
    assert.match(reason, /is not connected in this session \(failed\)/)
    assert.equal(calls, 1)
  },

  async 'verdict: needs-auth → deny at once'() {
    for (const status of ['needs-auth', 'disabled']) {
      const { reason, calls } = await verdictWith(READ_TOOL, [{ name: SLACK, status }])
      assert.match(reason, new RegExp(`not connected in this session \\(${status}\\)`))
      assert.equal(calls, 1, status)
    }
  },

  async 'verdict: pending then connected within the budget → allow'() {
    let calls = 0
    const status = async () => (++calls < 3 ? [{ name: SLACK, status: 'pending' }] : slackStatus(SLACK_TOOLS))
    const reason = await within(readOnlyVerdict(READ_TOOL, slackServer, READ_SERVERS, status, { waitMs: 2_000, pollMs: 20 }))
    assert.equal(reason, null)
    assert.equal(calls, 3)
    // Not listed yet counts as still connecting, too.
    let later = 0
    const appears = async () => (++later < 2 ? [] : slackStatus(SLACK_TOOLS))
    assert.equal(await within(readOnlyVerdict(READ_TOOL, slackServer, READ_SERVERS, appears, { waitMs: 2_000, pollMs: 20 })), null)
  },

  async 'verdict: pending past the budget → deny within budget + 1 poll'() {
    const waitMs = 300
    const pollMs = 50
    const started = Date.now()
    const { reason, calls } = await verdictWith(READ_TOOL, [{ name: SLACK, status: 'pending' }], { waitMs, pollMs })
    const elapsed = Date.now() - started
    assert.match(reason, /still connecting.*Try again in a moment/)
    assert.ok(calls >= 2, `polled ${calls} times`)
    assert.ok(elapsed >= waitMs - 5 && elapsed < waitMs + pollMs + 150, `took ${elapsed} ms`)
    assert.ok(CONNECTOR_CHECK_MS === 5_000)
  },

  async 'verdict: full connector → no status call'() {
    for (const [tool, server] of [[`mcp__${DRIVE}__drive_delete`, { name: DRIVE, source: 'dynamic' }], ['mcp__pms__create', { name: 'pms', source: 'dynamic' }], ['Bash', undefined]]) {
      let calls = 0
      const reason = await readOnlyVerdict(tool, server, READ_SERVERS, async () => { calls++; return [] }, { waitMs: 100 })
      assert.equal(reason, null, tool)
      assert.equal(calls, 0, tool)
    }
  },

  async 'verdict: server identified by mcp_server.name (unprefixed tool) → deny'() {
    const { reason, calls } = await verdictWith('slack_send_message', slackStatus(SLACK_TOOLS))
    assert.match(reason, /not marked read-only/)
    assert.equal(calls, 0)
    // And by the prefix when the CLI gives no provenance.
    const bare = await readOnlyVerdict(SEND_TOOL, undefined, READ_SERVERS, async () => slackStatus(SLACK_TOOLS), { waitMs: 100 })
    assert.match(bare, /not marked read-only/)
  },

  async 'verdict: provenance named unlike the run key → the prefix decides'() {
    // The CLI might name the server by its claude.ai name rather than the run key.
    const odd = { name: 'claude.ai Slack', source: 'dynamic' }
    const status = async () => slackStatus(SLACK_TOOLS)
    const send = await within(readOnlyVerdict(SEND_TOOL, odd, READ_SERVERS, status, { waitMs: 200, pollMs: 20 }))
    assert.notEqual(send, null, 'a write tool of a read connector was allowed')
    assert.match(send, /not marked read-only/)
    assert.equal(await within(readOnlyVerdict(READ_TOOL, odd, READ_SERVERS, status, { waitMs: 200, pollMs: 20 })), null)
    // Through the permission callback too.
    const options = { canUseTool: async () => ({ behavior: 'allow' }) }
    applyConnectorAccess(options, READ_SERVERS, () => ({ mcpServerStatus: status }), 200)
    assert.equal((await options.canUseTool(SEND_TOOL, {}, { mcpServer: odd })).behavior, 'deny')
  },

  async 'verdict: connected without a tool list → deny as still connecting'() {
    const { reason, calls } = await verdictWith(READ_TOOL, [{ name: SLACK, status: 'connected' }])
    assert.match(reason, /still connecting/)
    assert.ok(calls >= 2, `polled ${calls} times`)
  },

  async 'verdict: the entry named like the server decides, not the first one'() {
    const other = (status, tools) => ({ name: DRIVE, status, tools })
    const readEverywhere = [{ name: 'slack_send_message', annotations: { readOnly: true } }]
    const { reason } = await verdictWith(SEND_TOOL, [other('connected', readEverywhere), ...slackStatus(SLACK_TOOLS)])
    assert.match(reason, /not marked read-only/)
    const ok = await verdictWith(READ_TOOL, [other('failed'), ...slackStatus(SLACK_TOOLS)])
    assert.equal(ok.reason, null)
  },

  async 'verdict: readOnly truthy but not true → deny'() {
    for (const readOnly of ['true', 1, {}]) {
      const { reason } = await verdictWith(READ_TOOL, slackStatus([toolOf('slack_read_channel', { readOnly })]))
      assert.match(reason, /not marked read-only/, JSON.stringify(readOnly))
    }
  },

  async 'applyConnectorAccess: canUseTool path denies a write tool'() {
    const inner = []
    const options = { canUseTool: async (name) => { inner.push(name); return { behavior: 'allow' } } }
    applyConnectorAccess(options, READ_SERVERS, () => ({ mcpServerStatus: async () => slackStatus(SLACK_TOOLS) }), 200)
    const denied = await options.canUseTool(SEND_TOOL, {}, { mcpServer: slackServer })
    assert.equal(denied.behavior, 'deny')
    assert.match(denied.message, /not marked read-only/)
    assert.equal((await options.canUseTool(READ_TOOL, {}, { mcpServer: slackServer })).behavior, 'allow')
    assert.equal((await options.canUseTool('Write', {}, {})).behavior, 'allow')
    assert.deepEqual(inner, [READ_TOOL, 'Write'], 'a denied call never reaches the permission prompt')
  },

  async 'applyConnectorAccess: hook denies with onFailure block; no session → deny'() {
    const options = { hooks: { PreToolUse: [{ matcher: 'X', hooks: [] }] } }
    applyConnectorAccess(options, READ_SERVERS, () => null, 200)
    assert.equal(options.canUseTool, undefined, 'no callback is added where there was none')
    const added = options.hooks.PreToolUse[1]
    assert.equal(added.matcher, 'mcp__.*')
    assert.equal(added.onFailure, 'block')
    const out = await added.hooks[0]({ tool_name: READ_TOOL, tool_input: {}, mcp_server: slackServer })
    assert.equal(out.hookSpecificOutput.permissionDecision, 'deny')
    assert.match(out.hookSpecificOutput.permissionDecisionReason, /could not check/)
    assert.deepEqual(await added.hooks[0]({ tool_name: 'mcp__pms__x', tool_input: {}, mcp_server: { name: 'pms', source: 'dynamic' } }), {})
  },

  'applyConnectorAccess: no read connector → no hook, no wrapper'() {
    const ask = async () => ({ behavior: 'allow' })
    const options = { canUseTool: ask }
    applyConnectorAccess(options, new Set(), () => null)
    assert.equal(options.hooks, undefined)
    assert.equal(options.canUseTool, ask)
  },

  async 'spawned: SDK mcpServers carry no puppeteer_access'() {
    const s = await bypassRun()
    assert.deepEqual(s.options.mcpServers, SDK_MAP)
    assert.ok(!JSON.stringify(s.options).includes(RUN_ACCESS_KEY))
  },

  async 'spawned: read connector → hook matcher has onFailure block'() {
    const s = await bypassRun()
    const added = s.options.hooks.PreToolUse.filter((m) => m.onFailure === 'block')
    assert.deepEqual(added.map((m) => m.matcher), ['mcp__.*'])
  },

  async 'spawned: bypassPermissions → write tool denied by hook'() {
    const s = await bypassRun()
    assert.deepEqual(s.calls.map((c) => [c.tool, c.by, c.behavior]), [
      [READ_TOOL, 'none', 'allow'],
      [SEND_TOOL, 'hook', 'deny'],
      [`mcp__${DRIVE}__drive_delete`, 'none', 'allow'],
      ['mcp__pms__create', 'none', 'allow'],
    ])
  },

  async 'spawned: default mode → write denied by hook, read tool still asks'() {
    const s = await session({ permissionMode: 'default', mcpServers: RUN_MAP }, CALLS.slice(0, 2), OK_STATUS)
    assert.deepEqual(s.calls.map((c) => [c.by, c.behavior]), [['callback', 'allow'], ['hook', 'deny']])
  },

  async 'spawned: MOCK_MCP_STATUS fail → write and read denied'() {
    const s = await failRun()
    assert.deepEqual(s.calls.slice(0, 2).map((c) => [c.by, c.behavior]), [['hook', 'deny'], ['hook', 'deny']])
  },

  async 'spawned: full connector allowed with status fail'() {
    const s = await failRun()
    assert.deepEqual([s.calls[2].tool, s.calls[2].behavior], [`mcp__${DRIVE}__drive_delete`, 'allow'])
  },

  async 'spawned: plain server allowed with status fail'() {
    const s = await failRun()
    assert.deepEqual([s.calls[3].tool, s.calls[3].behavior], ['mcp__pms__create', 'allow'])
  },

  async 'spawned: no read connector → no extra hook, map unchanged'() {
    const s = await session({ permissionMode: 'bypassPermissions', mcpServers: SDK_MAP }, CALLS.slice(1), { MOCK_MCP_STATUS: 'fail' })
    assert.deepEqual(s.options.mcpServers, SDK_MAP)
    assert.deepEqual(s.options.hooks.PreToolUse.filter((m) => m.onFailure === 'block'), [])
    assert.deepEqual(s.calls.map((c) => c.behavior), ['allow', 'allow', 'allow'])
  },

  async 'spawned: a resumed run reads the level from its env fallback'() {
    const s = await session({ permissionMode: 'bypassPermissions' }, CALLS.slice(0, 2), { ...OK_STATUS, PUPPETEER_MCP_SERVERS: JSON.stringify(RUN_MAP) })
    assert.deepEqual(s.options.mcpServers, SDK_MAP)
    assert.deepEqual(s.calls.map((c) => c.behavior), ['allow', 'deny'])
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
