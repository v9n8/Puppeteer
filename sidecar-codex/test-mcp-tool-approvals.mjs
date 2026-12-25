#!/usr/bin/env node
// Which Puppeteer MCP tools Codex runs without its own approval
// (mcp-tool-approvals.mjs): the read-only tools of the built-in `puppeteer`
// server and the whole `puppeteer_github` server, whose broker is the real
// gate. Write tools of `puppeteer` and every other server keep the mode's
// approval: Auto and Plan still refuse them without a prompt, Ask asks, Bypass
// runs them; the server's note on that reaches the model.
//
// Pure cases run everywhere (CI): the `-c` args buildMcpConfig() and
// addGithubMcp() build, and that the gh shim the GitHub server runs is the same
// node script on every OS. The CLI cases drive the REAL `codex app-server`
// (PUPPETEER_CODEX_PATH, else `codex` on PATH; none, or Windows → `skipped`)
// with those args, the real sidecar-mcp server on a throwaway DB, the real
// github-broker-mcp.mjs + gh shim against a fake broker socket (its git tool
// against a fake git proxy, with the run's git env), and a user server. The
// model is the local fake Responses API; CODEX_HOME / HOME are a throwaway
// folder under the OS temp dir. No login, no network.
//
// Run: node test-mcp-tool-approvals.mjs   (from the sidecar-codex/ dir)

import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { homedir, tmpdir } from 'node:os'
import { delimiter, dirname, join, resolve, sep } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { Inconclusive, baseEnv, failedCasesLine, makeWorld, readCalls, removeWorld, runCases } from '../sidecar/test-fixtures/real-cli-harness.mjs'
import { CODEX_WRITE_NOTE, READ_TOOLS, WRITE_TOOLS } from '../sidecar-mcp/lib/tool-access.mjs'
import { encodeFrame, FRAME } from '../sidecar-proxy/relay.mjs'
import { brokerEnv, githubBrokerConfig } from './github-broker-config.mjs'
import { addGithubMcp, buildMcpConfig } from './mcp-config.mjs'
import { githubApprovalArgs, isBuiltinPuppeteer, loadReadTools, readToolApprovalArgs } from './mcp-tool-approvals.mjs'
import { policyFor } from './mode-switch.mjs'
import { localGit, runGitEnv, seedRepos, startGitProxy } from './test-fixture-git-proxy.mjs'
import { startResponsesApi } from './test-fixture-responses-api.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const MCP_SERVER = join(here, '..', 'sidecar', 'test-fixtures', 'guard-mcp-server.mjs')
const PUPPETEER_MCP = join(here, '..', 'sidecar-mcp', 'index.mjs')
const MIGRATIONS = join(here, '..', 'src-tauri', 'migrations')
const SHIM_DIR = join(here, '..', 'sidecar-proxy')
const SECRET = 'fake-run-secret-cx'
const PROXY_TOKEN = 'fake-proxy-cred-cx'
const approve = (server, tool) => `mcp_servers.${server}.tools.${tool}.approval_mode="approve"`

// The built-in server's config as with_builtin_puppeteer (src-tauri/src/commands/mcp.rs) builds it.
const builtinCfg = (dbPath, cwd) => ({
  type: 'stdio', command: process.execPath, args: [PUPPETEER_MCP],
  env: { PUPPETEER_DB_PATH: dbPath, PUPPETEER_PROJECT_ID: 'proj-1', PUPPETEER_RUN_ID: 'run-1', PUPPETEER_PROJECT_PATH: cwd, PUPPETEER_MCP_DISABLED_GROUPS: '' },
})

function mcpArgs(servers) {
  process.env.PUPPETEER_CODEX_MCP = JSON.stringify(servers)
  try { return buildMcpConfig() } finally { delete process.env.PUPPETEER_CODEX_MCP }
}

const pureCases = {
  'the built-in puppeteer server approves each read-only tool and no write tool'() {
    const { args } = mcpArgs({ puppeteer: builtinCfg('/tmp/data.db', '/tmp/p') })
    for (const tool of ['sessions_search', 'session_read', 'notes_list', 'slack_threads_search', 'git_status']) assert.ok(args.includes(approve('puppeteer', tool)), tool)
    for (const tool of READ_TOOLS) assert.equal(args.filter((a) => a === approve('puppeteer', tool)).length, 1, tool)
    for (const tool of ['notes_create', 'vps_run', 'skills_delete', 'session_archive', ...WRITE_TOOLS]) assert.ok(!args.includes(approve('puppeteer', tool)), tool)
    assert.ok(!args.some((a) => a.includes('default_tools_approval_mode')), 'the whole server is not approved')
  },
  'user servers and google keep their own approval'() {
    const { args } = mcpArgs({
      // A user server that happens to be named `puppeteer`: no built-in env keys.
      puppeteer: { type: 'stdio', command: 'node', args: ['mine.mjs'], env: { TOKEN_FILE: '/x' } },
      google: { type: 'stdio', command: 'node', args: ['google.mjs'], env: { PUPPETEER_BROKER_SOCK: '/b.sock', PUPPETEER_PROJECT_PATH: '/p' } },
      u: { type: 'stdio', command: 'node', args: ['u.mjs'] },
      h: { type: 'http', url: 'http://127.0.0.1:1/mcp' },
    })
    assert.deepEqual(args.filter((a) => a.includes('.tools.') || a.includes('approval_mode')), [])
    assert.equal(isBuiltinPuppeteer('puppeteer', { type: 'stdio', env: { PUPPETEER_DB_PATH: '/d' } }), false)
    assert.equal(isBuiltinPuppeteer('notpuppeteer', builtinCfg('/d', '/p')), false)
    assert.equal(isBuiltinPuppeteer('puppeteer', builtinCfg('/d', '/p')), true)
  },
  'the GitHub broker server runs without a Codex approval, also under a suffixed name'() {
    const server = { command: 'node', args: ['github-broker-mcp.mjs', '/s/gh', '/p'], env_vars: brokerEnv }
    const first = addGithubMcp({ args: [], env: {} }, { args: [], server }, new Set())
    assert.ok(first.args.includes('mcp_servers.puppeteer_github.default_tools_approval_mode="approve"'))
    const second = addGithubMcp({ args: [], env: {} }, { args: [], server }, new Set(['puppeteer_github']))
    assert.ok(second.args.includes('mcp_servers.puppeteer_github_2.default_tools_approval_mode="approve"'))
    assert.ok(!second.args.includes('mcp_servers.puppeteer_github.default_tools_approval_mode="approve"'))
  },
  'no arg carries the broker secret'() {
    const env = { PUPPETEER_BROKER_SOCK: '/b.sock', PUPPETEER_PROJECT_ID: 'p', PUPPETEER_RUN_ID: 'r', PUPPETEER_BROKER_AUTH: SECRET, PATH: [SHIM_DIR, '/usr/bin'].join(delimiter) }
    const { args } = addGithubMcp(mcpArgs({ puppeteer: builtinCfg('/tmp/data.db', '/tmp/p') }), githubBrokerConfig(env, '/tmp/p'), new Set(['puppeteer']))
    assert.ok(args.some((a) => a.includes('puppeteer_github.default_tools_approval_mode')), 'the GitHub server is there')
    assert.ok(!args.some((a) => a.includes(SECRET)))
  },
  'the gh shim the GitHub server runs is the node script gh.cmd wraps, on every OS'() {
    const env = { PUPPETEER_BROKER_SOCK: '/b.sock', PUPPETEER_PROJECT_ID: 'p', PUPPETEER_RUN_ID: 'r', PUPPETEER_BROKER_AUTH: SECRET, PATH: [SHIM_DIR, '/usr/bin'].join(delimiter) }
    const gh = githubBrokerConfig(env, '/tmp/p').server?.args[1]
    assert.equal(gh, join(SHIM_DIR, 'gh'))
    const script = readFileSync(gh, 'utf8')
    assert.match(script, /^#!\/usr\/bin\/env node\r?\n/) // a Windows checkout may turn it CRLF
    assert.match(script, /import \{ run \} from '\.\/shim\.mjs'/)
    assert.match(readFileSync(join(SHIM_DIR, 'gh.cmd'), 'utf8'), /@node "%~dp0gh" %\*/)
  },
  async 'without sidecar-mcp beside it, no read tool is approved and the GitHub server still is'() {
    assert.equal(await loadReadTools(), READ_TOOLS)
    const warned = []
    const none = await loadReadTools(pathToFileURL(join(tmpdir(), 'no-such-sidecar-mcp', 'tool-access.mjs')), (m) => warned.push(m))
    assert.equal(none.size, 0)
    assert.equal(warned.length, 1)
    assert.match(warned[0], /read tools will ask/)
    assert.deepEqual(readToolApprovalArgs('puppeteer', builtinCfg('/d', '/p'), none), [])
    // A sidecar-codex folder of its own (`codex_sidecar_path`) still loads.
    const lone = mkdtempSync(join(tmpdir(), 'pp-lone-codex-'))
    try {
      copyFileSync(join(here, 'mcp-tool-approvals.mjs'), join(lone, 'mcp-tool-approvals.mjs'))
      const probe = `const m = await import(${JSON.stringify(pathToFileURL(join(lone, 'mcp-tool-approvals.mjs')).href)})\n` +
        `console.log(JSON.stringify([m.readToolApprovalArgs('puppeteer', ${JSON.stringify(builtinCfg('/d', '/p'))}), m.githubApprovalArgs('mcp_servers.puppeteer_github')]))`
      const r = spawnSync(process.execPath, ['--input-type=module', '-e', probe], { encoding: 'utf8', timeout: 30_000 })
      assert.equal(r.status, 0, r.stderr)
      assert.deepEqual(JSON.parse(r.stdout), [[], githubApprovalArgs('mcp_servers.puppeteer_github')])
      assert.match(r.stderr, /read tools will ask for approval/)
    } finally {
      rmSync(lone, { recursive: true, force: true })
    }
  },
}

// ── the real Codex CLI ─────────────────────────────────────────────────────

// `{ bin }` or `{ skip }`. Windows is skipped: CI has no codex there, and its
// `.cmd` shim needs the JS entry test-guard-cli.mjs resolves.
function findCodex(env = process.env) {
  if (process.platform === 'win32') return { skip: 'the real-Codex cases run on macOS / Linux' }
  if (env.PUPPETEER_CODEX_PATH) return existsSync(env.PUPPETEER_CODEX_PATH) ? { bin: env.PUPPETEER_CODEX_PATH } : { skip: `PUPPETEER_CODEX_PATH ${env.PUPPETEER_CODEX_PATH} not found` }
  const bin = (env.PATH || '').split(delimiter).filter(Boolean).map((d) => join(d, 'codex')).find((f) => existsSync(f))
  return bin ? { bin } : { skip: 'no Codex CLI (set PUPPETEER_CODEX_PATH or put codex on PATH)' }
}

// No codex process may read or write the real ~/.codex.
function sealedEnv(world) {
  const env = { ...baseEnv(world), CODEX_HOME: world.config, PUPPETEER_FAKE_KEY: 'fake' }
  const tmp = resolve(tmpdir())
  for (const key of ['CODEX_HOME', 'HOME']) {
    const at = resolve(env[key])
    if (!at.startsWith(tmp + sep) || at.startsWith(join(homedir(), '.codex'))) throw new Error(`${key} ${at} is not a temp folder`)
  }
  return env
}

function realCodexSnapshot() {
  const files = ['config.toml', 'hooks.json', 'AGENTS.md']
  return Object.fromEntries(files.map((f) => {
    try { const st = statSync(join(homedir(), '.codex', f)); return [f, `${st.size}:${st.mtimeMs}`] } catch { return [f, 'missing'] }
  }))
}

const toml = (s) => JSON.stringify(s)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const worlds = []
const rows = [] // printed as a table at the end

// A fake broker on a socket in `world`: allows every gh call and prints the project id.
async function fakeBroker(world) {
  const observed = []
  const endpoint = join(world.root, 'b.sock')
  const server = createServer((conn) => {
    conn.once('data', (data) => {
      const req = JSON.parse(data.toString().split('\n')[0])
      observed.push(req)
      conn.end(Buffer.concat([
        Buffer.from('{"decision":"allow"}\n'),
        encodeFrame(FRAME.STDOUT, `broker ran gh ${req.argv.join(' ')} for ${req.project_id}\n`),
        encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}'),
      ]))
    })
  })
  await new Promise((r) => server.listen(endpoint, r))
  return { endpoint, observed, close: () => new Promise((r) => server.close(() => r())) }
}

// `fn(s)` runs in an app-server session of `mode` (policyFor) whose MCP servers
// are the production args: built-in `puppeteer`, `puppeteer_github`, user `u`.
// `s.turn(text)` returns `{ output, requests }`: what the model was told and the
// requests Codex sent this client during the turn (each answered `decline`).
// With `git`, the cwd is a repo whose origin a fake git proxy serves, and the
// run env carries the run's git config, as wire_broker sets it.
async function session(cli, api, mode, fn, { git = false } = {}) {
  const world = makeWorld('pp-mcp-appr-')
  worlds.push(world.root)
  let child
  let broker
  let proxy
  try {
    const env = sealedEnv(world)
    writeFileSync(join(world.config, 'config.toml'), `[projects.${toml(realpathSync(world.cwd))}]\ntrust_level = "trusted"\n`)
    const dbPath = join(world.root, 'data.db')
    const db = new DatabaseSync(dbPath)
    for (const f of readdirSync(MIGRATIONS).filter((f) => /^\d{4}_.*\.sql$/.test(f)).sort()) db.exec(readFileSync(join(MIGRATIONS, f), 'utf8'))
    db.prepare("INSERT INTO projects (id, name, path, created_at) VALUES ('proj-1', 'proj', ?, '2026-01-01T00:00:00Z')").run(world.cwd)
    db.close()
    broker = await fakeBroker(world)
    const runEnv = { PUPPETEER_BROKER_SOCK: broker.endpoint, PUPPETEER_PROJECT_ID: 'proj-1', PUPPETEER_RUN_ID: 'run-1', PUPPETEER_BROKER_AUTH: SECRET }
    let prHead
    if (git) {
      prHead = seedRepos(join(world.root, 'srv'), world.cwd, world.home)
      proxy = await startGitProxy({ root: join(world.root, 'srv'), token: PROXY_TOKEN })
      Object.assign(runEnv, runGitEnv(proxy.base, PROXY_TOKEN))
    }
    const servers = {
      puppeteer: builtinCfg(dbPath, world.cwd),
      u: { type: 'stdio', command: process.execPath, args: [MCP_SERVER, world.mcp, 'u', 'ping'] },
    }
    const github = githubBrokerConfig({ ...runEnv, PATH: [SHIM_DIR, env.PATH].join(delimiter) }, world.cwd)
    if (!github.server) throw new Inconclusive('githubBrokerConfig added no GitHub server')
    const { args } = addGithubMcp(mcpArgs(servers), github, new Set(Object.keys(servers)))
    assert.ok(!args.some((a) => a.includes(SECRET) || a.includes(PROXY_TOKEN)), 'a codex arg carries a run secret')
    const provider = [
      'model_provider="fake"', 'model="gpt-fake"', 'model_providers.fake.name="fake"',
      `model_providers.fake.base_url=${toml(api.baseUrl)}`, 'model_providers.fake.env_key="PUPPETEER_FAKE_KEY"',
      'model_providers.fake.wire_api="responses"', 'model_providers.fake.request_max_retries=0', 'model_providers.fake.stream_max_retries=0',
    ].flatMap((a) => ['-c', a])
    // Its own process group, so the cleanup can end what codex leaves behind.
    child = spawn(cli.bin, [...args, ...provider, 'app-server'], { cwd: world.cwd, env: { ...env, ...runEnv }, stdio: ['pipe', 'pipe', 'pipe'], detached: true })
    const killer = setTimeout(() => child.kill('SIGKILL'), 120_000)
    child.on('exit', () => clearTimeout(killer))
    let stderr = ''
    child.stderr.on('data', (c) => { stderr = (stderr + c).slice(-2000) })
    const pending = new Map()
    const requests = []
    let onTurnDone = () => {}
    let nextId = 1
    const rpc = (method, params) => new Promise((res, rej) => {
      const id = nextId++
      const timer = setTimeout(() => { pending.delete(id); rej(new Inconclusive(`${method}: no reply in 20 s; stderr: ${stderr.slice(-400)}`)) }, 20_000)
      pending.set(id, (m) => { clearTimeout(timer); if (m.error) rej(new Error(`${method}: ${JSON.stringify(m.error)}`)); else res(m.result) })
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
    })
    let buf = ''
    child.stdout.on('data', (c) => {
      buf += c
      for (let i; (i = buf.indexOf('\n')) >= 0; buf = buf.slice(i + 1)) {
        let m
        try { m = JSON.parse(buf.slice(0, i)) } catch { continue }
        if (m.id !== undefined && !m.method) { pending.get(m.id)?.(m); pending.delete(m.id); continue }
        if (m.id !== undefined) {
          requests.push({ method: m.method, params: m.params })
          const result = m.method === 'mcpServer/elicitation/request' ? { action: 'decline', content: null, _meta: null }
            : /requestApproval$/.test(m.method) ? { decision: 'decline' } : null
          child.stdin.write(JSON.stringify(result ? { jsonrpc: '2.0', id: m.id, result } : { jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'declined by test' } }) + '\n')
          continue
        }
        if (m.method === 'turn/completed') onTurnDone(m.params?.turn?.id)
      }
    })
    await rpc('initialize', { clientInfo: { name: 'puppeteer-mcp-approvals-test', version: '0' }, capabilities: { experimentalApi: true } })
    const policy = policyFor(mode, { env: {} })
    const thread = await rpc('thread/start', { cwd: world.cwd, approvalPolicy: policy.approvalPolicy, sandbox: policy.sandbox })
    await sleep(1500)
    const s = {
      world, broker, proxy, prHead, db: () => new DatabaseSync(dbPath, { readOnly: true }),
      async turn(text) {
        const before = requests.length
        const r = await rpc('turn/start', { threadId: thread.thread.id, input: [{ type: 'text', text, text_elements: [] }] })
        let timer
        await new Promise((res, rej) => {
          timer = setTimeout(() => rej(new Inconclusive(`turn "${text}" did not complete in 30 s; stderr: ${stderr.slice(-400)}`)), 30_000)
          onTurnDone = (id) => { if (id === r.turn.id) res() }
        }).finally(() => clearTimeout(timer))
        const call = text.slice('CALL '.length).split(' ')[0]
        const last = api.requests.at(-1)
        if (!api.requests.some((q) => q.offered.includes(`mcp__${call}`))) throw new Inconclusive(`${call} was never offered to the model`)
        return { output: last?.outputs.at(-1) ?? '', requests: requests.slice(before) }
      },
    }
    return await fn(s)
  } finally {
    if (child) {
      child.stdin.end()
      await new Promise((r) => { if (child.exitCode !== null || child.signalCode !== null) r(); else { child.once('exit', r); setTimeout(() => { child.kill('SIGKILL'); r() }, 3000) } })
      await endGroup(child.pid)
    }
    await broker?.close()
    await proxy?.close()
    removeWorld(world)
  }
}

// Codex starts a git fetch of its plugins into CODEX_HOME and leaves it running
// when it exits; removing the world under it fails with ENOTEMPTY. It stays in
// codex's process group: end the group and wait until it is gone. macOS answers
// EPERM while the group's last members are zombies not reaped yet.
async function endGroup(pgid) {
  const alive = () => {
    try { process.kill(-pgid, 0); return true } catch (e) { if (e.code === 'ESRCH') return false; if (e.code === 'EPERM') return true; throw e }
  }
  if (!alive()) return
  try { process.kill(-pgid, 'SIGKILL') } catch (e) { if (e.code !== 'ESRCH' && e.code !== 'EPERM') throw e }
  for (let i = 0; i < 50 && alive(); i++) await sleep(100)
  if (alive()) throw new Error(`codex's process group ${pgid} is still running after SIGKILL`)
}

const REFUSED = /requires approval, but approval policy is never/
const elicitedFor = (reqs, tool) => reqs.filter((q) => q.method === 'mcpServer/elicitation/request' && JSON.stringify(q.params).includes(tool))

async function run(s, mode, text) {
  const r = await s.turn(text)
  rows.push({ mode, text, output: r.output.replace(/\|/g, '/').replace(/\s+/g, ' ').slice(0, 140), requests: r.requests.map((q) => q.method).join(', ') || '—' })
  return r
}

const cliCases = (cli, api) => ({
  async 'Auto: gh through puppeteer_github reaches the broker; read tools and git fetch run; write and user tools are refused without a prompt'() {
    const from = api.requests.length
    await session(cli, api, 'auto', async (s) => {
      const gh = await run(s, 'auto', 'CALL puppeteer_github/gh {"argv":["pr","view","1"]}')
      assert.doesNotMatch(gh.output, /requires approval/)
      assert.match(gh.output, /broker ran gh pr view 1 for proj-1/)
      assert.deepEqual(s.broker.observed.map((q) => q.argv), [['pr', 'view', '1']])
      assert.deepEqual(gh.requests, [])
      const search = await run(s, 'auto', 'CALL puppeteer/sessions_search {"query":"x"}')
      assert.match(search.output, /No matches for \\?"x\\?" \(scanned 0 transcripts\)/)
      const notes = await run(s, 'auto', 'CALL puppeteer/notes_list {}')
      assert.match(notes.output, /No notes/i)
      assert.deepEqual([...search.requests, ...notes.requests], [])
      const write = await run(s, 'auto', 'CALL puppeteer/notes_create {"content":"x"}')
      assert.match(write.output, REFUSED)
      assert.deepEqual(write.requests, [])
      const db = s.db()
      try { assert.equal(db.prepare('SELECT COUNT(*) AS n FROM notes').get().n, 0) } finally { db.close() }
      const user = await run(s, 'auto', 'CALL u/ping')
      assert.match(user.output, REFUSED)
      assert.deepEqual(user.requests, [])
      assert.deepEqual(readCalls(s.world.mcp), [])
      // git that needs the network: outside the sandbox, with the env Codex forwards by name.
      const fetched = await run(s, 'auto', 'CALL puppeteer_github/git {"argv":["fetch","origin","pull/7/head:refs/remotes/origin/pr/7"]}')
      assert.doesNotMatch(fetched.output, /requires approval/)
      assert.match(fetched.output, /https:\/\/example\.test\/o\/r/)
      assert.deepEqual(fetched.requests, [])
      assert.equal(localGit(s.world.cwd, s.world.home, 'rev-parse', 'refs/remotes/origin/pr/7'), s.prHead)
      assert.ok(s.proxy.seen.some((q) => q.endsWith('git-upload-pack auth=puppeteer')), s.proxy.seen.join('\n'))
    }, { git: true })
    // The server's note on write tools reaches the model, so it can tell the user what to do.
    const turns = api.requests.slice(from).filter((q) => q.path.endsWith('/responses'))
    assert.ok(turns.length > 0 && turns.every((q) => q.found.includes(CODEX_WRITE_NOTE)), JSON.stringify(turns.map((q) => q.found.length)))
  },
  async 'Plan: read tools and gh run; write tools are refused without a prompt'() {
    await session(cli, api, 'plan', async (s) => {
      const search = await run(s, 'plan', 'CALL puppeteer/sessions_search {"query":"x"}')
      assert.match(search.output, /No matches for \\?"x\\?" \(scanned 0 transcripts\)/)
      const gh = await run(s, 'plan', 'CALL puppeteer_github/gh {"argv":["pr","view","2"]}')
      assert.match(gh.output, /broker ran gh pr view 2 for proj-1/)
      const write = await run(s, 'plan', 'CALL puppeteer/notes_create {"content":"x"}')
      assert.match(write.output, REFUSED)
      assert.deepEqual([...search.requests, ...gh.requests, ...write.requests], [])
      const db = s.db()
      try { assert.equal(db.prepare('SELECT COUNT(*) AS n FROM notes').get().n, 0) } finally { db.close() }
    })
  },
  async 'Bypass: write tools run, as the note tells the user'() {
    await session(cli, api, 'bypassPermissions', async (s) => {
      const write = await run(s, 'bypassPermissions', 'CALL puppeteer/notes_create {"content":"x"}')
      assert.doesNotMatch(write.output, /requires approval|rejected/)
      assert.deepEqual(write.requests, [])
      const db = s.db()
      try { assert.equal(db.prepare('SELECT COUNT(*) AS n FROM notes').get().n, 1) } finally { db.close() }
    })
  },
  async 'Ask: read tools and gh run unasked; write and user tools still ask'() {
    await session(cli, api, 'default', async (s) => {
      const search = await run(s, 'default', 'CALL puppeteer/sessions_search {"query":"x"}')
      assert.match(search.output, /No matches for \\?"x\\?" \(scanned 0 transcripts\)/)
      assert.deepEqual(search.requests, [])
      const gh = await run(s, 'default', 'CALL puppeteer_github/gh {"argv":["api","user"]}')
      assert.match(gh.output, /broker ran gh api user for proj-1/)
      assert.deepEqual(gh.requests, [])
      const write = await run(s, 'default', 'CALL puppeteer/notes_create {"content":"x"}')
      assert.equal(elicitedFor(write.requests, 'notes_create').length, 1, JSON.stringify(write.requests.map((q) => q.method)))
      assert.equal(write.requests.length, 1)
      const user = await run(s, 'default', 'CALL u/ping')
      assert.equal(elicitedFor(user.requests, 'ping').length, 1, JSON.stringify(user.requests.map((q) => q.method)))
      assert.equal(user.requests.length, 1)
      assert.deepEqual(readCalls(s.world.mcp), [])
    })
  },
})

let code = await runCases(pureCases)
const found = findCodex()
if (found.skip) {
  console.log(`skipped: ${found.skip}`)
} else {
  const probe = makeWorld('pp-mcp-appr-')
  let version
  try {
    version = spawnSync(found.bin, ['--version'], { cwd: probe.cwd, env: sealedEnv(probe), encoding: 'utf8', timeout: 30_000 }).stdout?.trim()
  } finally {
    removeWorld(probe)
  }
  console.log(`\n${version || 'codex (version unknown)'} at ${found.bin}`)
  const before = realCodexSnapshot()
  const api = await startResponsesApi({ needles: [CODEX_WRITE_NOTE] })
  try {
    code = Math.max(code, await runCases({
      ...cliCases(found, api),
      'no run secret reached a model request, the real ~/.codex is unchanged, no temp world is left'() {
        assert.ok(!JSON.stringify(api.requests).includes(SECRET))
        assert.ok(!JSON.stringify(api.requests).includes(PROXY_TOKEN))
        assert.deepEqual(realCodexSnapshot(), before)
        assert.deepEqual(worlds.filter((w) => existsSync(w)), [])
      },
    }))
  } finally {
    await api.close()
  }
  console.log('\n| Mode | Turn | Told the model | Requests to the client |\n|---|---|---|---|')
  for (const r of rows) console.log(`| ${r.mode} | \`${r.text}\` | ${r.output} | ${r.requests} |`)
}
const recap = failedCasesLine()
if (recap) console.log(recap)
process.exit(code)
