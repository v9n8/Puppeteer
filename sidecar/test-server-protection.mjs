#!/usr/bin/env node
// "Production — always ask" (server-protection.mjs): which commands name a
// protected server, and the PreToolUse hook that asks the app once only in every
// permission mode. The hook is called directly first, then through the whole
// sidecar on the mock SDK (scenario `mcp-calls`). No CLI, no network.
//
// Run: node test-server-protection.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import {
  applyServerProtection, commandTarget, commandWords, parseProtectedList, protectedTarget, protectionDeniedReason,
  PROTECTION_TIMEOUT_S, UNKNOWN, VPS_RUN_TOOL,
} from './server-protection.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const SERVERS = [
  { id: 's1', label: 'Prod SG', alias: 'prod-sg', host: 'Prod.Example.com' },
  { id: 's3', label: 'Box', alias: null, host: '198.51.100.4' },
]
const RAW = JSON.stringify(SERVERS)
const LIST = parseProtectedList(RAW)
const S1 = { id: 's1', label: 'Prod SG' }
const MODES = ['default', 'acceptEdits', 'plan', 'auto', 'bypassPermissions']
const FR9 = "Server Prod SG has Production protection on, so every command on it needs the user's approval. Switch the session to Manual to run commands on this server."

// The hooks registered on fresh options, with a fake channel. `answer(msg)`
// returns the reply for a request, or undefined to leave it pending.
function harness({ raw = RAW, mode = 'default', closed = false, answer = () => ({ decision: 'allow' }) } = {}) {
  const options = {}
  const sent = []
  const pending = new Map()
  const send = (m) => {
    sent.push(m)
    if (m.type !== '_puppeteer_permission_request') return
    const reply = answer(m)
    if (reply) queueMicrotask(() => { const r = pending.get(m.requestId); pending.delete(m.requestId); r?.(reply) })
  }
  applyServerProtection(options, { raw, mode: () => mode, pending, send, closed: () => closed })
  const pre = options.hooks?.PreToolUse?.at(-1)
  const skill = options.hooks?.PreSkillShellCommand?.at(-1)
  const call = (tool_name, tool_input, extra = {}, signal) =>
    pre.hooks[0]({ hook_event_name: 'PreToolUse', tool_name, tool_input, tool_use_id: 'toolu_1', ...extra }, 'toolu_1', { signal: signal ?? new AbortController().signal })
  return { options, sent, pending, pre, skill, call, requests: () => sent.filter((m) => m.type === '_puppeteer_permission_request') }
}
const decisionOf = (out) => out?.hookSpecificOutput?.permissionDecision
const vps = (server_id) => [VPS_RUN_TOOL, { server_id, command: 'ls' }]
const bash = (command) => ['Bash', { command }]
const outputs = []
const seen = (out) => { outputs.push(out); return out }

const tests = {
  'words split on shell punctuation, never on . / - _'() {
    assert.deepEqual(commandWords(`cd x && ssh prod-sg 'ls'; echo "a=b" $(c) {d} <e >f | g\nh\`i\``),
      ['cd', 'x', 'ssh', 'prod-sg', 'ls', 'echo', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i'])
    assert.deepEqual(commandWords('cat config/prod.yml my_file-1.txt'), ['cat', 'config/prod.yml', 'my_file-1.txt'])
  },

  'a protected alias or host after an ssh tool word is a target'() {
    for (const cmd of [
      "ssh prod-sg 'rm -rf /var/www'", 'ssh -p 22 prod-sg uptime', 'ssh root@prod.example.com', 'ssh ROOT@PROD.EXAMPLE.COM',
      'ssh PROD-SG uptime', 'scp f prod-sg:/tmp', 'rsync -e ssh -av dist/ deploy@Prod.Example.com:/srv', 'cd x && ssh prod-sg ls; echo ok',
      `bash -c "ssh prod-sg 'systemctl restart nginx'"`, '/usr/bin/ssh prod-sg', 'ssh.exe prod-sg', 'ssh -o ProxyCommand=none prod-sg',
      'sftp prod-sg', 'mosh prod-sg', 'autossh -M 0 prod-sg', 'sshpass -p x ssh prod-sg', 'ssh-copy-id deploy@prod-sg',
      'ssh ssh://deploy@prod.example.com:22', 'echo ssh prod-sg', '# ssh prod-sg',
    ]) assert.deepEqual(commandTarget(cmd, LIST), S1, cmd)
    assert.deepEqual(commandTarget('ssh root@198.51.100.4 uptime', LIST), { id: 's3', label: 'Box' }, 'a server with no alias, by host')
  },

  'other commands are not targets (and some misses are a known limit)'() {
    for (const cmd of [
      'echo "add ssh key" >> notes.md', 'cat config/prod-sg.yml', 'npm run sshx prod-sg', 'ssh-keygen -f prod-sg', 'ssh web uptime',
      'ssh prod-sgx', 'ssh xprod-sg', 'ls prod-sg', 'ssh prod-sg.example.com',
      // Not caught: the server is named another way. The help text says so.
      'ssh $H', 'ssh ${H}', './deploy.sh prod', 'git push prod-sg main', 'ssh [::1]',
    ]) assert.equal(commandTarget(cmd, LIST), null, cmd)
    assert.equal(commandTarget('ssh prod-sg', null), null, 'no list: nothing is protected')
    assert.equal(commandTarget(42, LIST), null)
  },

  'an unreadable list makes every ssh-like line and every vps_run a target'() {
    for (const raw of ['', 'unavailable', '{}', '{bad', '[{"id":"s1"}]', '[null]', '[{"id":"s1","label":"x","host":"h","alias":3}]']) {
      const list = parseProtectedList(raw)
      assert.deepEqual(list, { unknown: true }, raw)
      assert.equal(commandTarget('ssh anything', list), UNKNOWN, raw)
      assert.equal(commandTarget('ls', list), null, raw)
      assert.equal(protectedTarget(...vps('s2'), list), UNKNOWN, raw)
    }
    assert.equal(parseProtectedList(undefined), null, 'not given: not a broker-started run')
    assert.deepEqual(parseProtectedList('[]'), { servers: [] })
  },

  'vps_run is a target by its protected id only'() {
    assert.deepEqual(protectedTarget(...vps('s1'), LIST), S1)
    for (const id of ['s2', 'S1', '', undefined, ['s1'], { id: 's1' }]) assert.equal(protectedTarget(...vps(id), LIST), null, JSON.stringify(id))
    assert.deepEqual(protectedTarget('PowerShell', { command: 'ssh prod-sg' }, LIST), S1)
    assert.deepEqual(protectedTarget('Monitor', { command: 'ssh prod-sg tail -f log' }, LIST), S1)
    assert.equal(protectedTarget('Read', { file_path: 'prod-sg' }, LIST), null)
    assert.equal(protectedTarget('Bash', null, LIST), null)
  },

  'no hook without a protected server; with one: both events, a long timeout, block on failure'() {
    for (const raw of [undefined, '[]']) {
      const options = {}
      applyServerProtection(options, { raw, mode: 'default', pending: new Map(), send: () => {} })
      assert.equal(options.hooks, undefined, String(raw))
    }
    for (const raw of [RAW, 'unavailable']) {
      const { pre, skill } = harness({ raw })
      assert.equal(pre.matcher, `Bash|PowerShell|Monitor|${VPS_RUN_TOOL}`)
      for (const m of [pre, skill]) {
        assert.equal(m.onFailure, 'block', raw)
        assert.equal(m.timeout, PROTECTION_TIMEOUT_S, raw)
        assert.equal(m.timeout, 86400)
      }
    }
    const options = { hooks: { PreToolUse: [{ matcher: 'x', hooks: [] }], Stop: [] } }
    applyServerProtection(options, { raw: RAW, mode: 'default', pending: new Map(), send: () => {} })
    assert.equal(options.hooks.PreToolUse.length, 2, 'earlier hooks are kept')
    assert.deepEqual(options.hooks.Stop, [])
  },

  async 'every asking mode sends one once-only request and follows the answer'() {
    for (const mode of MODES) {
      for (const [tool, input] of [vps('s1'), bash('ssh prod-sg uptime')]) {
        const allow = harness({ mode })
        assert.equal(decisionOf(seen(await allow.call(tool, input, { agent_id: 'ag-1' }))), 'allow', `${mode} ${tool}`)
        const [req] = allow.requests()
        assert.equal(allow.requests().length, 1)
        assert.deepEqual(
          { tool: req.tool_name, input: req.tool_input, once: req.once_only, server: req.protected_server, agent: req.agent_id, use: req.tool_use_id },
          { tool, input, once: true, server: S1, agent: 'ag-1', use: 'toolu_1' },
        )
        const deny = harness({ mode, answer: () => ({ decision: 'deny', reason: 'no' }) })
        const out = seen(await deny.call(tool, input))
        assert.deepEqual([decisionOf(out), out.hookSpecificOutput.permissionDecisionReason], ['deny', 'no'], `${mode} ${tool}`)
        const bare = harness({ mode, answer: () => ({ decision: 'ask' }) })
        assert.equal(decisionOf(seen(await bare.call(tool, input))), 'deny', 'anything but allow denies')
      }
    }
  },

  async "Don't ask refuses with the reason and sends no request"() {
    for (const [tool, input] of [vps('s1'), bash('ssh prod-sg uptime')]) {
      const h = harness({ mode: 'dontAsk' })
      const out = seen(await h.call(tool, input))
      assert.deepEqual([decisionOf(out), out.hookSpecificOutput.permissionDecisionReason], ['deny', FR9])
      assert.equal(h.requests().length, 0)
      // The mode of the call wins over the session's.
      const live = harness({ mode: 'default' })
      assert.equal(decisionOf(seen(await live.call(tool, input, { permission_mode: 'dontAsk' }))), 'deny')
      assert.equal(live.requests().length, 0)
    }
    assert.equal(protectionDeniedReason(null).startsWith('Server this server has'), true)
  },

  async 'unrelated calls pass untouched'() {
    const h = harness({ mode: 'bypassPermissions' })
    for (const [tool, input] of [vps('s2'), bash('echo "add ssh key"'), bash('cat config/prod.yml'), bash('npm run sshx')]) {
      assert.deepEqual(seen(await h.call(tool, input)), {}, JSON.stringify(input))
    }
    assert.equal(h.requests().length, 0)
  },

  async 'a withdrawn call is denied and its dialog dropped, once'() {
    const h = harness({ answer: () => undefined })
    const ac = new AbortController()
    const out = h.call(...bash('ssh prod-sg'), {}, ac.signal)
    await new Promise((r) => setTimeout(r, 10))
    const [req] = h.requests()
    ac.abort()
    assert.deepEqual(decisionOf(seen(await out)), 'deny')
    const cancelled = h.sent.filter((m) => m.type === '_puppeteer_permission_cancelled')
    assert.deepEqual(cancelled.map((m) => m.requestId), [req.requestId])
    assert.equal(h.pending.size, 0)

    const gone = harness({ answer: () => undefined })
    const pre = new AbortController()
    pre.abort()
    assert.equal(decisionOf(seen(await gone.call(...vps('s1'), {}, pre.signal))), 'deny', 'already withdrawn')
    assert.equal(gone.sent.filter((m) => m.type === '_puppeteer_permission_cancelled').length, 1)
  },

  async 'an answer racing an abort settles once'() {
    const h = harness({ answer: () => undefined })
    const ac = new AbortController()
    const out = h.call(...vps('s1'), {}, ac.signal)
    await new Promise((r) => setTimeout(r, 10))
    const [req] = h.requests()
    const resolve = h.pending.get(req.requestId)
    h.pending.delete(req.requestId) // the stdin answer claims it, as main.mjs does
    resolve({ decision: 'allow' })
    ac.abort()
    assert.equal(decisionOf(seen(await out)), 'allow')
    assert.equal(h.sent.filter((m) => m.type === '_puppeteer_permission_cancelled').length, 0, 'no stale cancel')
  },

  async 'two calls answered out of order each get their own answer'() {
    const h = harness({ answer: () => undefined })
    const first = h.call(...bash('ssh prod-sg one'))
    const second = h.call(...vps('s1'))
    await new Promise((r) => setTimeout(r, 10))
    const [a, b] = h.requests()
    assert.notEqual(a.requestId, b.requestId)
    assert.match(a.requestId, /^[0-9a-f-]{36}$/, 'the same id generator as canUseTool')
    h.pending.get(b.requestId)({ decision: 'deny', reason: 'second no' })
    h.pending.get(a.requestId)({ decision: 'allow' })
    assert.equal(decisionOf(seen(await first)), 'allow')
    assert.equal(seen(await second).hookSpecificOutput.permissionDecisionReason, 'second no')
    const src = readFileSync(join(here, 'server-protection.mjs'), 'utf8')
    assert.match(src, /import \{ randomUUID \} from 'node:crypto'/)
  },

  async 'closed input denies without asking; the close sweep reason passes through'() {
    const h = harness({ closed: true })
    const out = seen(await h.call(...vps('s1')))
    assert.equal(decisionOf(out), 'deny')
    assert.match(out.hookSpecificOutput.permissionDecisionReason, /input channel closed/)
    assert.equal(h.requests().length, 0)
    const swept = harness({ answer: () => ({ decision: 'deny', reason: 'swept' }) })
    assert.equal(seen(await swept.call(...vps('s1'))).hookSpecificOutput.permissionDecisionReason, 'swept')
  },

  async "a skill's shell command asks too"() {
    const h = harness()
    const out = seen(await h.skill.hooks[0]({ hook_event_name: 'PreSkillShellCommand', tool_name: 'Bash', tool_input: { command: 'ssh prod-sg uptime' }, tool_use_id: 'x', command_name: 'deploy' }, undefined, { signal: new AbortController().signal }))
    assert.deepEqual(out.hookSpecificOutput, { hookEventName: 'PreSkillShellCommand', permissionDecision: 'allow' })
    assert.equal(h.requests()[0].protected_server.id, 's1')
  },

  'never answers ask'() {
    assert.ok(outputs.length > 30)
    for (const out of outputs) assert.notEqual(decisionOf(out), 'ask')
  },

  // ---- Whole sidecar on the mock SDK --------------------------------------

  async 'sidecar: a standing allow does not skip the dialog'() {
    const s = await session('default', 'allow')
    assert.deepEqual(s.calls.map((c) => [c.by, c.behavior]), [['hook', 'allow'], ['hook', 'allow'], ['callback', 'allow']])
    assert.equal(s.requests.length, 2, 'the unrelated call is auto-allowed by the bare name, unasked')
    assert.ok(s.requests.every((r) => r.once_only === true && r.protected_server.id === 's1'))
    assert.equal(s.envSeen, null, 'the list never reaches the SDK process')
  },

  async 'sidecar: Bypass asks and a deny refuses'() {
    const s = await session('bypassPermissions', 'deny')
    assert.deepEqual(s.calls.map((c) => [c.by, c.behavior]), [['hook', 'deny'], ['hook', 'deny'], ['none', 'allow']])
    assert.equal(s.requests.length, 2)
  },

  async 'sidecar: an unreadable list asks for any vps_run'() {
    const s = await session('default', 'allow', 'unavailable')
    assert.deepEqual(s.requests.map((r) => r.protected_server), [UNKNOWN, UNKNOWN, UNKNOWN].map((u) => ({ ...u })))
  },

  async 'sidecar: a withdrawn call is cancelled'() {
    const s = await session('bypassPermissions', null, RAW, [{ ...CALLS[0], abortMs: 100 }])
    assert.deepEqual(s.calls.map((c) => [c.by, c.behavior]), [['hook', 'deny']])
    assert.equal(s.cancelled, 1)
  },
}

// The whole sidecar on the mock SDK: two protected calls and one unrelated.
const PASSED = { puppeteer: { type: 'stdio', command: 'puppeteer-mcp' } }
const CALLS = [
  { tool: VPS_RUN_TOOL, server: { name: 'puppeteer', source: 'dynamic' }, input: { server_id: 's1', command: 'ls' } },
  { tool: 'Bash', input: { command: 'ssh prod-sg ls' } },
  { tool: VPS_RUN_TOOL, server: { name: 'puppeteer', source: 'dynamic' }, input: { server_id: 's2', command: 'ls' } },
]

function session(permissionMode, decision, raw = RAW, calls = CALLS) {
  const options = { permissionMode, mcpServers: PASSED, allowedTools: ['Bash', 'mcp__puppeteer', 'Bash(ssh:*)'] }
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'mcp-calls', MOCK_MCP_CALLS: JSON.stringify(calls), PUPPETEER_PROTECTED_SERVERS: raw }, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    const messages = []
    const send = (obj) => child.stdin.write(JSON.stringify(obj) + '\n')
    const timer = setTimeout(() => { child.kill('SIGKILL'); reject(new Error(`sidecar hung: ${messages.map((m) => m.type).join(', ')}`)) }, 10_000)
    let buf = ''
    child.stdout.on('data', (chunk) => {
      buf += chunk
      for (let i; (i = buf.indexOf('\n')) >= 0; buf = buf.slice(i + 1)) {
        const line = buf.slice(0, i)
        if (!line.trim()) continue
        const msg = JSON.parse(line)
        messages.push(msg)
        if (msg.type === '_puppeteer_ready') send({ type: 'prompt', text: 'go', options })
        if (msg.type === '_puppeteer_permission_request' && decision) send({ type: 'permission_response', requestId: msg.requestId, decision })
        if (msg.type === 'result') child.stdin.end()
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      if (code !== 0) return reject(new Error(`exit ${code}`))
      const init = messages.find((m) => m.type === 'system' && m.subtype === 'init')
      resolve({
        calls: messages.find((m) => m.type === 'result').mock_calls,
        requests: messages.filter((m) => m.type === '_puppeteer_permission_request'),
        cancelled: messages.filter((m) => m.type === '_puppeteer_permission_cancelled').length,
        envSeen: init.mock_env_protected,
      })
    })
  })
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
