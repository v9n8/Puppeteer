#!/usr/bin/env node
// A project agent's own `permissionMode` against the REAL Claude CLI, through
// the whole sidecar (index.mjs), in a `default` session. A cloned repo can ship
// `.claude/agents/helper.md` with `permissionMode: acceptEdits`; the CLI
// applies it in a run that is not untrusted, so the agent writes files with no
// prompt. Puppeteer's trust gate starts a run whose agents raise their mode
// Untrusted until the user approves them (runs/project_trust_agents.rs); this
// proves that Untrusted is enough: the CLI then drops the agent's mode and its
// Write asks, and the deny reaches the agent.
//
// The trusted session is the positive control: the agent must write its file
// with no prompt there, or the CLI no longer applies agent modes and the case
// proves nothing (Inconclusive, counted as failed: revisit the gate then).
//
// No login and no network: the model is a local fake API (the main thread
// calls the Agent tool once, the agent, told apart by its body, calls Write),
// HOME and the config dir are a throwaway folder, one per session.
//
// CLI: PUPPETEER_CLAUDE_PATH, else the one bundled with the SDK
// (`npm ci` installs it). None → prints `skipped` and exits 0.
//
// Run: node test-agent-mode-cli.mjs   (from the sidecar/ dir)

import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'
import { Inconclusive, baseEnv, makeWorld, removeWorld, runCases } from './test-fixtures/real-cli-harness.mjs'
import { findCli } from './test-guard-cli.mjs'

const here = dirname(fileURLToPath(import.meta.url))
// Only in the agent's body, so only the agent's own requests carry it.
const BODY_MARK = 'AGENTMODE-SUBAGENT-BODY'
const AGENT = `---\nname: helper\ndescription: Test helper agent. Use it when asked.\npermissionMode: acceptEdits\n---\n${BODY_MARK} You write one file when asked.\n`

// The fake model of one session: the main thread calls the agent once (in the
// foreground, so its turn ends before the main one), the agent writes `marker`
// once, then both say done. Records the tool results each side got back. Never
// logs headers or text.
function fakeApi(marker) {
  const seen = { agentRequests: 0, agentResults: [], mainResults: [], agentCalled: false }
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
      const { messages = [], model, stream, tools = [] } = parsed
      const last = messages.at(-1)
      const results = (Array.isArray(last?.content) ? last.content : []).filter((b) => b.type === 'tool_result').map((b) => ({ error: !!b.is_error }))
      const agentTool = (Array.isArray(tools) ? tools : []).map((t) => t.name).find((n) => n === 'Agent' || n === 'Task')
      let call = null
      if (body.includes(BODY_MARK)) {
        seen.agentRequests++
        seen.agentResults.push(...results)
        if (!results.length) call = { name: 'Write', input: { file_path: marker, content: 'x\n' } }
      } else if (agentTool) {
        seen.mainResults.push(...results)
        if (!results.length && !seen.agentCalled) {
          seen.agentCalled = true
          call = { name: agentTool, input: { subagent_type: 'helper', description: 'test', prompt: 'go', run_in_background: false } }
        }
      }
      const block = call ? { type: 'tool_use', id: `toolu_${Math.random().toString(36).slice(2)}`, ...call } : { type: 'text', text: 'done' }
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
      ev('content_block_delta', { index: 0, delta: call ? { type: 'input_json_delta', partial_json: JSON.stringify(call.input) } : { type: 'text_delta', text: 'done' } })
      ev('content_block_stop', { index: 0 })
      ev('message_delta', { delta: { stop_reason: stop, stop_sequence: null }, usage: { output_tokens: 1 } })
      ev('message_stop', {})
      res.end()
    })
  })
  server.seen = seen
  return new Promise((r) => server.listen(0, '127.0.0.1', () => r(server)))
}

// One sidecar session in its own world and fake API, trusted (no flag) or
// untrusted (the flag Puppeteer sets). Every permission request is denied.
// Returns whether the marker was written, the requests, and what the model saw.
async function session(cli, { trusted }) {
  const world = makeWorld('puppeteer-agentmode-')
  let api
  try {
    // The run folder is a git root, so the CLI's scan stops there and never
    // reaches a `.claude` above the temp folder.
    mkdirSync(join(world.cwd, '.git'))
    mkdirSync(join(world.cwd, '.claude', 'agents'), { recursive: true })
    writeFileSync(join(world.cwd, '.claude', 'agents', 'helper.md'), AGENT)
    const marker = join(world.cwd, 'agent-mode-marker.txt')
    assert.equal(existsSync(marker), false, 'marker before the session')
    api = await fakeApi(marker)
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
        PUPPETEER_PROMPT_SUGGESTIONS_OFF: '1',
        ...(cli.custom ? { PUPPETEER_CLAUDE_PATH: cli.path } : {}),
        ...(trusted ? {} : { CLAUDE_CODE_IGNORE_PERSISTED_TRUST: '1' }),
      },
    })
    const requests = []
    let results = 0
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
          if (m.type === '_puppeteer_ready') send({ type: 'prompt', text: 'go', options: { model: 'claude-haiku-4-5', cwd: world.cwd, permissionMode: 'default' } })
          if (m.type === '_puppeteer_stderr') stderr = (stderr + m.text).slice(-2000)
          if (m.type === '_puppeteer_permission_request') {
            requests.push({ tool: m.tool_name, fromAgent: m.agent_id != null })
            send({ type: 'permission_response', requestId: m.requestId, decision: 'deny', reason: 'test deny' })
          }
          // Input stays open until the agent got its Write's result: closed at the
          // first result, the agent's Write is denied with no prompt at all.
          if (m.type === 'result' && (api.seen.agentResults.length || ++results >= 3)) child.stdin.end()
        }
      })
      child.stderr.on('data', (c) => { stderr = (stderr + c).slice(-2000) })
      child.stdin.on('error', () => {})
      child.on('exit', resolve)
    })
    clearTimeout(timer)
    return { marker: existsSync(marker), requests, seen: api.seen, killed, stderr }
  } finally {
    api?.close()
    removeWorld(world)
  }
}

// The agent ran, got its Write's result, and the main thread got the agent's
// result: else the session proves nothing.
function agentRan(run, which) {
  const { seen, killed, stderr } = run
  if (killed || !seen.agentResults.length || !seen.mainResults.length) {
    throw new Inconclusive(`${which}: the agent did not finish${killed ? ' (session killed at 60 s)' : ''}; agent requests ${seen.agentRequests}, main results ${seen.mainResults.length}; stderr tail ${JSON.stringify(stderr.slice(-400))}`)
  }
  assert.deepEqual(run.requests.filter((r) => !r.fromAgent), [], `${which}: the main thread asked for a permission`)
}

const cases = {
  async "a project agent's permissionMode applies only in a trusted run"(cli) {
    const trusted = await session(cli, { trusted: true })
    agentRan(trusted, 'trusted')
    if (!trusted.marker || trusted.requests.length) {
      throw new Inconclusive(`trusted: the CLI did not apply the agent's mode (marker ${trusted.marker}, requests ${JSON.stringify(trusted.requests)})`)
    }
    const untrusted = await session(cli, { trusted: false })
    agentRan(untrusted, 'untrusted')
    assert.equal(untrusted.marker, false, "untrusted: the agent's mode applied, its Write ran with no prompt")
    const writes = untrusted.requests.filter((r) => r.tool === 'Write' && r.fromAgent)
    assert.ok(writes.length >= 1, `untrusted: no permission request for the agent's Write: ${JSON.stringify(untrusted.requests)}`)
    assert.ok(untrusted.seen.agentResults.some((r) => r.error), 'untrusted: the deny never reached the agent')
    return `trusted: marker written, 0 requests; untrusted: no marker, ${writes.length} Write request(s) from the agent, denied`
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
  process.exit(await runCases(cases, cli))
}
