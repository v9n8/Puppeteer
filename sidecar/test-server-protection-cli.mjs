#!/usr/bin/env node
// "Production — always ask" against the REAL Claude CLI, through the whole
// sidecar (index.mjs). The hook (server-protection.mjs) asks the app itself and
// returns allow / deny; these cases prove the CLI takes that answer:
//   - Bypass, the user denies: the tool does not run, the model gets an error.
//   - Bypass, the user allows after a pause: the tool runs (positive control:
//     if it fails while the deny case passes, Bypass cannot ask and must deny instead).
//   - Manual with the server auto-allowed by a bare name: still one dialog.
//   - Manual, a server that is not protected: no dialog, the tool runs.
//   - Bypass with a deny rule for the tool: the hook's allow never lifts it.
//   - Plan: the protected dialog still comes first (`vps_run` and an ssh line);
//     a Deny stops the call, an Allow leaves Plan mode's own ask in place.
//
// No login and no network: the model is a local fake API that calls the tool in
// the prompt's `CALL <tool> <json>` line once; the `puppeteer` MCP server is
// test-fixtures/guard-mcp-server.mjs, which logs each call that really ran.
// HOME and the config dir are a throwaway folder per session.
//
// CLI: PUPPETEER_CLAUDE_PATH, else the one bundled with the SDK (`npm ci`
// installs it). None → prints `skipped` and exits 0.
//
// Run: node test-server-protection-cli.mjs   (from the sidecar/ dir)

import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'
import { Inconclusive, baseEnv, makeWorld, readCalls, removeWorld, runCases } from './test-fixtures/real-cli-harness.mjs'
import { findCli } from './test-guard-cli.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const MCP_SERVER = join(here, 'test-fixtures', 'guard-mcp-server.mjs')
const PROTECTED = JSON.stringify([{ id: 's1', label: 'Prod SG', alias: 'prod-sg', host: '203.0.113.9' }])
const TOOL = 'mcp__puppeteer__vps_run'

// Calls the tool of the prompt's CALL line once, then says done. Never logs
// headers or text.
function fakeApi() {
  const server = createServer((req, res) => {
    let body = ''
    req.on('data', (c) => { body += c })
    req.on('end', () => {
      if (!req.url.startsWith('/v1/messages') || req.url.includes('count_tokens')) {
        res.writeHead(200, { 'content-type': 'application/json' }).end('{"input_tokens":1}')
        return
      }
      let parsed = {}
      try { parsed = JSON.parse(body) } catch { /* answered as text */ }
      const { messages = [], model, stream } = parsed
      const blocks = Array.isArray(messages.at(-1)?.content) ? messages.at(-1).content : [{ type: 'text', text: String(messages.at(-1)?.content) }]
      const answered = blocks.some((b) => b.type === 'tool_result')
      const call = !answered && blocks.map((b) => /^CALL (\S+) (.+)$/m.exec(b.text ?? '')).find(Boolean)
      const block = call ? { type: 'tool_use', id: `toolu_${Math.random().toString(36).slice(2)}`, name: call[1], input: JSON.parse(call[2]) } : { type: 'text', text: 'done' }
      const message = { id: `msg_${Math.random().toString(36).slice(2)}`, type: 'message', role: 'assistant', model, content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 1, output_tokens: 1 } }
      const stop = call ? 'tool_use' : 'end_turn'
      if (!stream) {
        res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ...message, content: [block], stop_reason: stop }))
        return
      }
      res.writeHead(200, { 'content-type': 'text/event-stream' })
      const ev = (type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`)
      ev('message_start', { message })
      ev('content_block_start', { index: 0, content_block: call ? { ...block, input: {} } : { type: 'text', text: '' } })
      ev('content_block_delta', { index: 0, delta: call ? { type: 'input_json_delta', partial_json: call[2] } : { type: 'text_delta', text: 'done' } })
      ev('content_block_stop', { index: 0 })
      ev('message_delta', { delta: { stop_reason: stop, stop_sequence: null }, usage: { output_tokens: 1 } })
      ev('message_stop', {})
      res.end()
    })
  })
  return new Promise((r) => server.listen(0, '127.0.0.1', () => r(server)))
}

// A Bash line naming the protected alias next to an ssh word, so the hook
// treats it as a command on that server; running it only writes SHELL_MARK in
// the run's folder (no ssh starts, no network on any OS).
const SHELL_MARK = 'shell-ran.txt'
const SSH_LINE = `echo ssh prod-sg uptime > ${SHELL_MARK}`

// One session that calls `vps_run` on `serverId` (or Bash with `shell`). Every
// permission request is answered `decision` after `delayMs`. Returns the
// requests, what ran on the server or the shell, and the tool results the model got.
async function session(api, cli, { mode, serverId = 's1', shell, decision, delayMs = 0, allowedTools, settings }) {
  const world = makeWorld('puppeteer-protect-')
  try {
    mkdirSync(join(world.cwd, '.git'))
    if (settings) writeFileSync(join(world.config, 'settings.json'), JSON.stringify(settings))
    const child = spawn(process.execPath, [join(here, 'index.mjs')], {
      cwd: world.cwd,
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
      env: {
        ...baseEnv(world),
        CLAUDE_CONFIG_DIR: world.config,
        ANTHROPIC_BASE_URL: `http://127.0.0.1:${api.address().port}`,
        ANTHROPIC_API_KEY: 'sk-ant-fake',
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1',
        DISABLE_AUTOUPDATER: '1',
        ENABLE_TOOL_SEARCH: 'false',
        PUPPETEER_UNWATCHED: '1',
        PUPPETEER_PROTECTED_SERVERS: PROTECTED,
        ...(cli.custom ? { PUPPETEER_CLAUDE_PATH: cli.path } : {}),
      },
    })
    const requests = []
    const results = []
    let stderr = ''
    let killed = false
    const timer = setTimeout(() => { killed = true; child.kill('SIGKILL') }, 60_000)
    await new Promise((resolve) => {
      let buf = ''
      const send = (m) => child.stdin.write(JSON.stringify(m) + '\n')
      child.stdout.on('data', (c) => {
        buf += c
        for (let i; (i = buf.indexOf('\n')) >= 0; buf = buf.slice(i + 1)) {
          let m
          try { m = JSON.parse(buf.slice(0, i)) } catch { continue }
          if (m.type === '_puppeteer_ready') {
            const options = {
              model: 'claude-haiku-4-5', cwd: world.cwd, permissionMode: mode,
              mcpServers: { puppeteer: { type: 'stdio', command: process.execPath, args: [MCP_SERVER, world.mcp, 'puppeteer', 'vps_run'] } },
              ...(allowedTools ? { allowedTools } : {}),
            }
            const call = shell ? `Bash ${JSON.stringify({ command: shell })}` : `${TOOL} ${JSON.stringify({ server_id: serverId, command: 'uptime' })}`
            send({ type: 'prompt', text: `CALL ${call}`, options })
          }
          if (m.type === '_puppeteer_stderr') stderr = (stderr + m.text).slice(-2000)
          if (m.type === '_puppeteer_permission_request') {
            requests.push(m)
            setTimeout(() => send({ type: 'permission_response', requestId: m.requestId, decision, reason: 'test deny' }), delayMs)
          }
          if (m.type === 'user' && Array.isArray(m.message?.content)) {
            for (const b of m.message.content) if (b.type === 'tool_result') results.push({ error: !!b.is_error, text: JSON.stringify(b.content) })
          }
          if (m.type === 'result') child.stdin.end()
        }
      })
      child.stderr.on('data', (c) => { stderr = (stderr + c).slice(-2000) })
      child.stdin.on('error', () => {})
      child.on('exit', resolve)
    })
    clearTimeout(timer)
    return { requests, ran: readCalls(world.mcp), shellRan: existsSync(join(world.cwd, SHELL_MARK)), results, killed, stderr }
  } finally {
    removeWorld(world)
  }
}

// The model's call reached the CLI and came back with a result, else the case proves nothing.
function reached(run, which) {
  if (run.killed || !run.results.length) {
    throw new Inconclusive(`${which}: no tool result${run.killed ? ' (session killed at 60 s)' : ''}; requests ${run.requests.length}; stderr tail ${JSON.stringify(run.stderr.slice(-400))}`)
  }
}
const vpsRan = (run) => run.ran.filter((l) => l.startsWith('puppeteer vps_run'))
function oneProtectedAsk(run, which) {
  assert.equal(run.requests.length, 1, `${which}: requests ${JSON.stringify(run.requests.map((r) => r.tool_name))}`)
  assert.equal(run.requests[0].once_only, true, which)
  assert.equal(run.requests[0].protected_server?.id, 's1', which)
}

const cases = {
  async 'Bypass: a denied call does not run'(api, cli) {
    const run = await session(api, cli, { mode: 'bypassPermissions', decision: 'deny' })
    reached(run, 'bypass deny')
    oneProtectedAsk(run, 'bypass deny')
    assert.deepEqual(vpsRan(run), [], 'bypass deny: the tool ran')
    assert.ok(run.results.at(-1).error, 'bypass deny: the model got no error')
  },
  async 'Bypass: an allowed call runs, after the user took their time'(api, cli) {
    const run = await session(api, cli, { mode: 'bypassPermissions', decision: 'allow', delayMs: 1500 })
    reached(run, 'bypass allow')
    oneProtectedAsk(run, 'bypass allow')
    assert.deepEqual(vpsRan(run), ['puppeteer vps_run model'], 'bypass allow: the hook allow did not run the tool')
  },
  async 'Manual: a bare auto-allowed name still asks, once'(api, cli) {
    const run = await session(api, cli, { mode: 'default', decision: 'allow', allowedTools: ['mcp__puppeteer'] })
    reached(run, 'manual')
    oneProtectedAsk(run, 'manual')
    assert.deepEqual(vpsRan(run), ['puppeteer vps_run model'])
  },
  async 'Manual: a server that is not protected runs without a dialog'(api, cli) {
    const run = await session(api, cli, { mode: 'default', serverId: 's2', decision: 'deny', allowedTools: ['mcp__puppeteer'] })
    reached(run, 'unprotected')
    assert.equal(run.requests.length, 0)
    assert.deepEqual(vpsRan(run), ['puppeteer vps_run model'])
  },
  async "Bypass: the hook's allow never lifts a deny rule"(api, cli) {
    const run = await session(api, cli, { mode: 'bypassPermissions', decision: 'allow', settings: { permissions: { deny: [TOOL] } } })
    reached(run, 'deny rule')
    assert.deepEqual(vpsRan(run), [], 'deny rule: a denied tool ran')
    return `${run.requests.length} dialog(s) before the deny rule applied`
  },
  // Observed on the bundled CLI: Plan mode runs the hook, so the protected
  // dialog comes first and a Deny stops the call. An Allow there does not lift
  // Plan mode's own limit: the CLI then asks its usual permission, so the call
  // runs only after two Allows.
  async 'Plan: a protected call asks first, a denied one never runs'(api, cli) {
    for (const [which, shell] of [['plan vps_run deny', undefined], ['plan ssh deny', SSH_LINE]]) {
      const run = await session(api, cli, { mode: 'plan', shell, decision: 'deny' })
      reached(run, which)
      oneProtectedAsk(run, which)
      assert.deepEqual(vpsRan(run), [], `${which}: the tool ran`)
      assert.equal(run.shellRan, false, `${which}: the shell line ran`)
      assert.ok(run.results.at(-1).error, `${which}: the model got no error`)
    }
    const run = await session(api, cli, { mode: 'plan', shell: SSH_LINE, decision: 'allow' })
    reached(run, 'plan ssh allow')
    assert.equal(run.requests.length, 2, `plan ssh allow: requests ${JSON.stringify(run.requests.map((r) => r.tool_name))}`)
    assert.equal(run.requests[0].protected_server?.id, 's1', 'plan ssh allow: the protected dialog did not come first')
    assert.equal(run.requests[1].protected_server, undefined, 'plan ssh allow: the second dialog is protected too, not the usual one')
    assert.equal(run.shellRan, true, 'plan ssh allow: two Allows did not run the line')
  },
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const cli = findCli({
    env: process.env,
    platform: process.platform,
    arch: process.arch,
    musl: process.platform === 'linux' && !process.report?.getReport?.().header?.glibcVersionRuntime,
    resolve: createRequire(import.meta.url).resolve,
  })
  if (!cli) {
    console.log('skipped: no Claude CLI (set PUPPETEER_CLAUDE_PATH or run npm ci in sidecar/)')
    process.exit(0)
  }
  console.log(`CLI: ${cli.path}${cli.custom ? ' (PUPPETEER_CLAUDE_PATH)' : ' (bundled with the SDK)'}\n`)
  const api = await fakeApi()
  const code = await runCases(cases, api, cli)
  api.close()
  process.exit(code)
}
