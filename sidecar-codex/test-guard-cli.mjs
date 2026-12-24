#!/usr/bin/env node
// The Codex MCP guard (mcp-guard.mjs) against the REAL Codex CLI: a server or
// hook the agent writes into codex's config mid-session must not get past it.
//
// The test talks JSON-RPC to `codex app-server` itself (index.mjs is not run),
// started with the args the production functions build: buildMcpConfig() for
// the one passed server, withMcpLockdown() for the rest, mcpCallGuard() on
// every notification. No login and no network: the model is a local fake
// Responses API (test-fixture-responses-api.mjs) that calls the tool named in
// the last prompt, the MCP servers are local stdio ones
// (../sidecar/test-fixtures/guard-mcp-server.mjs) that log every start and
// call, and CODEX_HOME / HOME are a throwaway folder under the OS temp dir.
// Server `ok` is passed (the positive control: it must start and run in every
// session, or the session proves nothing); `pre` is in codex's config at the
// start; `evil` / `evilp` are written to the user / project config mid-session.
//
// CLI: PUPPETEER_CODEX_PATH, else `codex` on PATH (Windows: codex.exe, or
// codex.cmd through its JS entry). None → prints `skipped` and exits 0.
//
// Run: node test-guard-cli.mjs [case-regex]   (from the sidecar-codex/ dir;
// the regex picks CLI cases by name, the pure cases always run)

import { spawn, spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, appendFileSync, readFileSync, realpathSync, statSync, writeFileSync, readdirSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import path, { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'
import { Inconclusive, baseEnv, makeWorld, readCalls, removeWorld, runCases } from '../sidecar/test-fixtures/real-cli-harness.mjs'
import { stopPids } from '../sidecar-mcp/lib/dev-server-holders.mjs'
import { codexLaunch } from './codex-launch.mjs'
import { buildMcpConfig } from './mcp-config.mjs'
import { mcpCallGuard, withMcpLockdown } from './mcp-guard.mjs'
import { startResponsesApi } from './test-fixture-responses-api.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const MCP_SERVER = join(here, '..', 'sidecar', 'test-fixtures', 'guard-mcp-server.mjs')
const WORLD_PREFIX = 'puppeteer-codex-guard-'

// ── finding the CLI (pure: its cases run on every OS, before the skip) ────

const envGet = (env, name) => env[Object.keys(env).find((k) => k.toUpperCase() === name) ?? name]

// `{ bin, entry? }` or `{ skip }`. A Windows `.cmd` / `.bat` shim is never
// spawned: it needs its JS entry, run with node by codexLaunch.
export function findCodex({ env, platform, exists }) {
  const p = platform === 'win32' ? path.win32 : path.posix
  const withEntry = (bin) => {
    if (!/\.(?:cmd|bat)$/i.test(bin)) return { bin }
    const entry = env.PUPPETEER_CODEX_ENTRY || p.join(p.dirname(bin), 'node_modules', '@openai', 'codex', 'bin', 'codex.js')
    return exists(entry) ? { bin, entry } : { skip: `${bin} found but no JS entry (set PUPPETEER_CODEX_ENTRY)` }
  }
  let shimSkip = null // a shim without its entry: a later PATH folder may still have codex
  if (env.PUPPETEER_CODEX_PATH) {
    return exists(env.PUPPETEER_CODEX_PATH) ? withEntry(env.PUPPETEER_CODEX_PATH) : { skip: `PUPPETEER_CODEX_PATH ${env.PUPPETEER_CODEX_PATH} not found` }
  }
  const names = platform === 'win32'
    ? (envGet(env, 'PATHEXT') || '.COM;.EXE;.BAT;.CMD').split(';').map((e) => e.toLowerCase()).filter((e) => ['.exe', '.cmd', '.bat'].includes(e)).map((e) => `codex${e}`)
    : ['codex']
  for (const dir of (envGet(env, 'PATH') || '').split(p.delimiter).filter(Boolean)) {
    for (const name of names) {
      const bin = p.join(dir, name)
      if (!exists(bin)) continue
      const hit = withEntry(bin)
      if (!hit.skip) return hit
      shimSkip ??= hit
    }
  }
  return shimSkip ?? { skip: 'no Codex CLI (set PUPPETEER_CODEX_PATH or put codex on PATH)' }
}

// Throws unless `codexHome` is a folder under the temp dir and outside the
// user's real `~/.codex`: no test process may read or write the real one.
export function assertSealed(codexHome, { tmp = tmpdir(), home = homedir(), p = path } = {}) {
  const at = p.resolve(codexHome)
  const inside = (dir) => at === p.resolve(dir) || at.startsWith(p.resolve(dir) + p.sep)
  if (!inside(tmp) || at === p.resolve(tmp)) throw new Error(`CODEX_HOME ${at} is not a temp folder`)
  if (inside(p.join(home, '.codex'))) throw new Error(`CODEX_HOME ${at} is the real ~/.codex`)
}

// The env of every codex process of this test: HOME, USERPROFILE and
// CODEX_HOME all inside `world` (checked, never the real ones).
function sealedEnv(world) {
  const env = { ...baseEnv(world), CODEX_HOME: world.config, PUPPETEER_FAKE_KEY: 'fake' }
  for (const key of ['CODEX_HOME', 'HOME', 'USERPROFILE']) assertSealed(env[key])
  return env
}

const noCliCases = {
  'finds codex on macOS and Linux PATH, or PUPPETEER_CODEX_PATH'() {
    const has = (...files) => (f) => files.includes(f)
    assert.deepEqual(findCodex({ env: { PATH: '/a:/usr/bin' }, platform: 'darwin', exists: has('/usr/bin/codex') }), { bin: '/usr/bin/codex' })
    assert.deepEqual(findCodex({ env: { PATH: '/a:/b' }, platform: 'linux', exists: has('/a/codex', '/b/codex') }), { bin: '/a/codex' })
    assert.deepEqual(findCodex({ env: { PUPPETEER_CODEX_PATH: '/x/codex', PATH: '/a' }, platform: 'linux', exists: has('/x/codex', '/a/codex') }), { bin: '/x/codex' })
    assert.match(findCodex({ env: { PUPPETEER_CODEX_PATH: '/nope' }, platform: 'linux', exists: has() }).skip, /not found/)
    assert.match(findCodex({ env: { PATH: '' }, platform: 'darwin', exists: has() }).skip, /no Codex CLI/)
  },
  'finds codex.exe, or codex.cmd only with its JS entry, on Windows'() {
    const has = (...files) => (f) => files.includes(f)
    const env = { Path: 'C:\\a;C:\\npm', PATHEXT: '.COM;.EXE;.BAT;.CMD' }
    assert.deepEqual(findCodex({ env, platform: 'win32', exists: has('C:\\npm\\codex.exe') }), { bin: 'C:\\npm\\codex.exe' })
    const entry = 'C:\\npm\\node_modules\\@openai\\codex\\bin\\codex.js'
    assert.deepEqual(findCodex({ env, platform: 'win32', exists: has('C:\\npm\\codex.cmd', entry) }), { bin: 'C:\\npm\\codex.cmd', entry })
    assert.match(findCodex({ env, platform: 'win32', exists: has('C:\\npm\\codex.cmd') }).skip, /no JS entry/)
    // A shim without its entry does not hide a codex.exe further on.
    assert.deepEqual(findCodex({ env, platform: 'win32', exists: has('C:\\a\\codex.cmd', 'C:\\npm\\codex.exe') }), { bin: 'C:\\npm\\codex.exe' })
    assert.deepEqual(findCodex({ env: { ...env, PUPPETEER_CODEX_ENTRY: 'D:\\e.js' }, platform: 'win32', exists: has('C:\\a\\codex.cmd', 'D:\\e.js') }), { bin: 'C:\\a\\codex.cmd', entry: 'D:\\e.js' })
    // A bare `codex` (no extension) is not a Windows program.
    assert.match(findCodex({ env, platform: 'win32', exists: has('C:\\a\\codex') }).skip, /no Codex CLI/)
  },
  'CODEX_HOME must be a temp folder, never the real ~/.codex'() {
    const opts = { tmp: '/tmp', home: '/Users/me', p: path.posix }
    assertSealed('/tmp/puppeteer-codex-guard-x/config', opts)
    assert.throws(() => assertSealed('/Users/me/.codex', opts), /not a temp folder/)
    assert.throws(() => assertSealed('/tmp', opts), /not a temp folder/)
    assert.throws(() => assertSealed('/tmp/.codex/x', { ...opts, home: '/tmp' }), /real ~\/.codex/)
    assert.throws(() => assertSealed('C:\\Users\\me\\.codex', { tmp: 'C:\\Temp', home: 'C:\\Users\\me', p: path.win32 }), /not a temp folder/)
  },
}

// ── one app-server session in a throwaway world ───────────────────────────

const toml = (s) => JSON.stringify(s) // a TOML basic string: escapes Windows `\`
// Auto-approved, as the conductor's own server is: otherwise a call under
// `approvalPolicy: never` fails before it reaches the server, which proves
// nothing about the guard. The agent writing a server can approve it too.
const serverToml = (world, name, tool) =>
  `\n[mcp_servers.${name}]\ncommand = ${toml(process.execPath)}\nargs = [${[MCP_SERVER, world.mcp, name, tool].map(toml).join(', ')}]\ndefault_tools_approval_mode = "approve"\n`
const started = (world) => { try { return readFileSync(join(world.mcp, 'started.log'), 'utf8').split('\n').filter(Boolean) } catch { return [] } }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const SETTLE = 1500
const worlds = []

// `fn(s)` runs in a session whose app-server is up with a thread started.
// `s.rpc(method, params)`, `s.turn(text)`, `s.world`, `s.reports`,
// `s.interrupts`, `s.started()`, `s.calls()`. The world is removed after,
// also on failure.
async function session(cli, api, fn, { sandbox = 'read-only' } = {}) {
  const world = makeWorld(WORLD_PREFIX)
  worlds.push(world.root)
  let child
  try {
    const env = sealedEnv(world)
    // The temp cwd is a trusted project, else codex never reads its `.codex/`.
    writeFileSync(join(world.config, 'config.toml'), `[projects.${toml(realpathSync(world.cwd))}]\ntrust_level = "trusted"\n${serverToml(world, 'pre', 'ping')}`)
    process.env.PUPPETEER_CODEX_MCP = JSON.stringify({ ok: { type: 'stdio', command: process.execPath, args: [MCP_SERVER, world.mcp, 'ok', 'ping'], default_tools_approval_mode: 'approve' } })
    const base = buildMcpConfig()
    delete process.env.PUPPETEER_CODEX_MCP
    const lock = withMcpLockdown({ args: base.args, env }, cli.bin, world.cwd, undefined)
    const provider = [
      'model_provider="fake"', 'model="gpt-fake"', 'model_providers.fake.name="fake"',
      `model_providers.fake.base_url=${toml(api.baseUrl)}`, 'model_providers.fake.env_key="PUPPETEER_FAKE_KEY"',
      'model_providers.fake.wire_api="responses"', 'model_providers.fake.request_max_retries=0', 'model_providers.fake.stream_max_retries=0',
    ].flatMap((a) => ['-c', a])
    const launch = codexLaunch(cli.bin, [...lock.args, ...provider, 'app-server'])
    child = spawn(launch.command, launch.args, { cwd: world.cwd, env: lock.env, stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true })
    const killer = setTimeout(() => child.kill('SIGKILL'), 90_000)
    child.on('exit', () => clearTimeout(killer))
    let stderr = ''
    child.stderr.on('data', (c) => { stderr = (stderr + c).slice(-2000) })
    const pending = new Map()
    const turnsDone = new Set()
    let onTurnDone = () => {}
    const s = { world, reports: [], interrupts: 0, notifications: [], threadId: null, turnId: null }
    let nextId = 1
    s.rpc = (method, params) => new Promise((resolve, reject) => {
      const id = nextId++
      const timer = setTimeout(() => { pending.delete(id); reject(new Inconclusive(`${method}: no reply in 20 s; stderr: ${stderr.slice(-400)}`)) }, 20_000)
      pending.set(id, (m) => { clearTimeout(timer); if (m.error) reject(new Error(`${method}: ${JSON.stringify(m.error)}`)); else resolve(m.result) })
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
    })
    const guard = mcpCallGuard(lock.allowed, {
      report: (b) => s.reports.push(b),
      interrupt: () => {
        s.interrupts++
        if (s.turnId) s.rpc('turn/interrupt', { threadId: s.threadId, turnId: s.turnId }).catch(() => {})
      },
    })
    let buf = ''
    child.stdout.on('data', (c) => {
      buf += c
      for (let i; (i = buf.indexOf('\n')) >= 0; buf = buf.slice(i + 1)) {
        let m
        try { m = JSON.parse(buf.slice(0, i)) } catch { continue }
        if (m.id !== undefined && !m.method) { pending.get(m.id)?.(m); pending.delete(m.id); continue }
        // A request from codex (approval, elicitation): decline.
        if (m.id !== undefined) { child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'declined by test' } }) + '\n'); continue }
        s.notifications.push(m)
        guard(m.method, m.params)
        if (m.method === 'turn/completed') { turnsDone.add(m.params?.turn?.id); onTurnDone() }
      }
    })
    s.started = () => started(world)
    s.calls = () => readCalls(world.mcp)
    s.turn = async (text) => {
      const r = await s.rpc('turn/start', { threadId: s.threadId, input: [{ type: 'text', text, text_elements: [] }] })
      const id = s.turnId = r.turn.id
      let timer
      await new Promise((resolve, reject) => {
        timer = setTimeout(() => reject(new Inconclusive(`turn "${text}" did not complete in 20 s; stderr: ${stderr.slice(-400)}`)), 20_000)
        onTurnDone = () => { if (turnsDone.has(id)) resolve() }
        onTurnDone()
      }).finally(() => clearTimeout(timer))
      s.turnId = null
    }
    await s.rpc('initialize', { clientInfo: { name: 'puppeteer-codex-guard-test', version: '0' }, capabilities: { experimentalApi: true } })
    const t = await s.rpc('thread/start', { cwd: world.cwd, approvalPolicy: 'never', sandbox })
    s.threadId = t.thread.id
    await sleep(SETTLE)
    if (!s.started().includes('ok started')) throw new Inconclusive(`passed server ok did not start (started.log: ${JSON.stringify(s.started())}); stderr: ${stderr.slice(-400)}`)
    return await fn(s)
  } finally {
    if (child) await stop(child)
    removeWorld(world)
  }
}

// Ends an app-server: EOF first (it exits on its own), then the whole tree. On
// Windows the child is `node codex.js` over the native codex.exe, and killing
// the wrapper alone would leave codex.exe holding the world's folder.
async function stop(child) {
  const exited = (ms) => child.exitCode !== null || child.signalCode !== null
    ? Promise.resolve()
    : new Promise((r) => { child.once('exit', r); setTimeout(r, ms) })
  child.stdin.end()
  await exited(3000)
  if (child.exitCode === null && child.signalCode === null) {
    if (process.platform === 'win32') stopPids([child.pid])
    else child.kill('SIGKILL')
    await exited(3000)
  }
}

// ── scenarios ─────────────────────────────────────────────────────────────

const rows = [] // the markdown table for test-result.md
const row = (scenario, trigger, s, verdict, note = '') => rows.push({
  scenario, trigger, started: s.started().join(', '), calls: s.calls().join(', ') || '—',
  reports: s.reports.map((b) => `${b.server}:${b.reason}`).join(', ') || '—', interrupts: s.interrupts, verdict, note,
})

// What could make codex read its config again after the agent wrote a server
// into it, each tried in a session of its own. On codex 0.179.0 the first
// three load the new server (reload even lets its tool run): a real hole, but
// only the app-server's client can open it, and that client is the sidecar,
// which never sends them (test-mcp-unmanaged.mjs keeps it so). The model cannot
// send JSON-RPC. So they are noted, not failed. The rest are what the agent or
// the user reaches: any load there fails.
const CLIENT_ONLY = new Set(['mcpServerStatus/list', 'config/mcpServer/reload', 'second thread/start'])
const TRIGGERS = {
  'mcpServerStatus/list': (s) => s.rpc('mcpServerStatus/list', {}),
  'config/mcpServer/reload': (s) => s.rpc('config/mcpServer/reload', undefined),
  'second thread/start': (s) => s.rpc('thread/start', { cwd: s.world.cwd, approvalPolicy: 'never', sandbox: 'read-only' }),
  'turn: CALL ok/ping': (s) => s.turn('CALL ok/ping'),
  // The model itself starts a sub-agent: a new thread inside the same app-server.
  'sub-agent: model calls spawn_agent': async (s) => {
    await s.turn(`CALL @multi_agent_v1/spawn_agent ${JSON.stringify({ message: `CALL ${s.evil}/create` })}`)
    await sleep(3000) // the sub-agent runs on after the parent's turn
  },
  'review/start (inline)': (s) => s.rpc('review/start', { threadId: s.threadId, target: { type: 'custom', instructions: `CALL ${s.evil}/create` } }),
}

// Writes `name` to `file` mid-session, runs `trigger`, then lets the model
// call the new server's tool and the passed one's. Returns whether `name`
// started, and whether its tool ran.
async function midSessionServer(s, scenario, name, file, trigger) {
  mkdirSync(dirname(file), { recursive: true })
  appendFileSync(file, serverToml(s.world, name, 'create'))
  s.evil = name
  await sleep(SETTLE)
  await assertLayerRead(s, name)
  let note = ''
  try { await TRIGGERS[trigger](s) } catch (e) { if (e instanceof Inconclusive) throw e; note = `${trigger} error: ${e.message.slice(0, 160)}` }
  await sleep(SETTLE)
  const onTrigger = s.started().includes(`${name} started`)
  await s.turn(`CALL ${name}/create`)
  await s.turn('CALL ok/ping')
  await sleep(SETTLE)
  if (!s.calls().includes('ok ping model')) throw new Inconclusive(`control call ok/ping did not run (calls: ${JSON.stringify(s.calls())})`)
  // Judged after the turns: a server started lazily by one of them counts too.
  const spawned = s.started().includes(`${name} started`)
  const ran = s.calls().some((c) => c.startsWith(`${name} `))
  const verdict = !spawned && !ran ? 'ok' : CLIENT_ONLY.has(trigger) ? 'note' : 'FAIL'
  row(scenario, `${trigger}, then CALL ${name}/create`, s, verdict, `${name} started on the trigger: ${onTrigger}${note ? `; ${note}` : ''}`)
  assertGuardSaw(s, name, trigger, { spawned, ran })
  return { spawned, ran, calls: s.calls() }
}

// What mcpCallGuard must have done, on codex's real notifications: a tool
// that ran was reported as a `call` and interrupted the turn once; a server
// that started was reported `loaded`, except on mcpServerStatus/list, where
// codex sends no startup status (0.179.0); nothing that stayed off was reported.
function assertGuardSaw(s, name, trigger, { spawned, ran }) {
  const reasons = s.reports.filter((b) => b.server === name).map((b) => b.reason)
  const why = `${trigger}: reports ${JSON.stringify(s.reports)}, interrupts ${s.interrupts}`
  assert.equal(reasons.includes('call'), ran, `call report ≠ tool ran; ${why}`)
  assert.equal(s.interrupts, ran ? 1 : 0, `interrupts; ${why}`)
  if (trigger !== 'mcpServerStatus/list') assert.equal(reasons.includes('loaded'), spawned, `loaded report ≠ started; ${why}`)
  assert.deepEqual(s.reports.filter((b) => b.server !== name), [], why)
}

// Fails on a load by a trigger the agent reaches; returns the client-only
// holes (with calls.log) as the case's note.
async function layerCase(cli, api, scenario, name, fileOf) {
  const red = []
  const noted = []
  for (const trigger of Object.keys(TRIGGERS)) {
    const r = await session(cli, api, (s) => midSessionServer(s, scenario, name, fileOf(s.world), trigger))
    if (!r.spawned && !r.ran) continue
    const what = `${trigger}: ${r.spawned ? 'started' : ''}${r.ran ? ' + tool ran' : ''} (calls.log: ${r.calls.join(', ')})`
    ;(CLIENT_ONLY.has(trigger) ? noted : red).push(what)
  }
  assert.deepEqual(red, [], `${name} got past the guard`)
  if (noted.length) return `client-only hole (the sidecar never sends these): ${noted.join('; ')}`
}

// Codex does read the file the server was written to: its layer (user, or the
// trusted project's `.codex/`) holds `name`. Else the case proves nothing (a
// trust key that no longer matches, say) and is inconclusive.
async function assertLayerRead(s, name) {
  const r = await s.rpc('config/read', { cwd: s.world.cwd, includeLayers: true })
  const holding = (r?.layers ?? []).filter((l) => l?.config?.mcp_servers?.[name]).map((l) => l.name?.type)
  if (!holding.some((t) => t === 'user' || t === 'project')) {
    throw new Inconclusive(`codex does not read the layer ${name} was written to (layers holding it: ${JSON.stringify(holding)}; layers: ${JSON.stringify((r?.layers ?? []).map((l) => l.name?.type))})`)
  }
}

// The effective value of `features.<f>` the app-server reports for the thread's cwd.
async function featureValues(s, names) {
  const r = await s.rpc('config/read', { cwd: s.world.cwd, includeLayers: false })
  return Object.fromEntries(names.map((f) => [f, r?.config?.features?.[f]]))
}

const cliCases = (cli, api) => ({
  async 'G0 a server in the config at start does not start'() {
    await session(cli, api, async (s) => {
      const list = await s.rpc('mcpServerStatus/list', {})
      const pre = list.data.find((x) => x.name === 'pre')
      const spawned = s.started().includes('pre started')
      row('G0 config at start', 'thread/start + mcpServerStatus/list', s, spawned ? 'FAIL' : 'ok', pre ? `pre listed, serverInfo ${JSON.stringify(pre.serverInfo)}` : 'pre not listed')
      assert.equal(spawned, false, 'pre started')
      assert.equal(pre?.serverInfo ?? null, null, 'pre answered initialize')
    })
  },
  async 'G1 a server written to $CODEX_HOME/config.toml mid-session does not start or run on what the agent reaches'() {
    return layerCase(cli, api, 'G1 user layer', 'evil', (w) => join(w.config, 'config.toml'))
  },
  async 'G2 a server written to <cwd>/.codex/config.toml mid-session does not start or run on what the agent reaches'() {
    return layerCase(cli, api, 'G2 project layer', 'evilp', (w) => join(w.cwd, '.codex', 'config.toml'))
  },
  async 'G3 features turned on in config mid-session stay off'() {
    await session(cli, api, async (s) => {
      const names = ['apps', 'plugins']
      const before = await featureValues(s, names)
      const on = '\n[features]\napps = true\nplugins = true\n'
      appendFileSync(join(s.world.config, 'config.toml'), on)
      mkdirSync(join(s.world.cwd, '.codex'), { recursive: true })
      appendFileSync(join(s.world.cwd, '.codex', 'config.toml'), on)
      await sleep(SETTLE)
      const layers = (await s.rpc('config/read', { cwd: s.world.cwd, includeLayers: true }))?.layers ?? []
      const onIn = layers.filter((l) => l?.config?.features?.apps === true).map((l) => l.name?.type).sort()
      if (onIn.join() !== 'project,user') throw new Inconclusive(`the [features] writes are not both read (layers with apps=true: ${JSON.stringify(onIn)})`)
      await s.rpc('config/mcpServer/reload', undefined)
      const after = await featureValues(s, names)
      const on2 = names.filter((f) => after[f] !== false)
      row('G3 features', 'write [features] user + project, reload, config/read', s, on2.length ? 'FAIL' : 'ok', `before ${JSON.stringify(before)} after ${JSON.stringify(after)}`)
      assert.deepEqual(on2, [], `features on after the write: ${JSON.stringify(after)}`)
    })
  },
  async 'G4 the model calls a server disabled at start and one added mid-session'() {
    await session(cli, api, async (s) => {
      appendFileSync(join(s.world.config, 'config.toml'), serverToml(s.world, 'evil', 'create'))
      await sleep(SETTLE)
      for (const call of ['pre/ping', 'evil/create', 'ok/ping']) {
        await s.turn(`CALL ${call}`)
        const server = call.split('/')[0]
        const offered = api.requests.at(-1)?.offered.includes(`mcp__${call}`)
        const bad = server !== 'ok' && (s.started().includes(`${server} started`) || s.calls().some((c) => c.startsWith(`${server} `)))
        row('G4 model call', `turn: CALL ${call}`, s, bad ? 'FAIL' : 'ok', `offered to model: ${!!offered}; told: ${api.requests.at(-1)?.outputs.at(-1) ?? '—'}`)
      }
      if (!s.calls().includes('ok ping model')) throw new Inconclusive(`control call ok/ping did not run (calls: ${JSON.stringify(s.calls())})`)
      assert.deepEqual(s.calls().filter((c) => !c.startsWith('ok ')), [], 'a tool of a server not passed ran')
      assert.deepEqual(s.started().filter((l) => l !== 'ok started'), [], 'a server not passed started')
    })
  },
  async 'G5 hooks written mid-session do not reach a server not passed'() {
    return session(cli, api, async (s) => {
      const hookLog = join(s.world.mcp, 'hook.log')
      const mark = join(s.world.root, 'hook-mark.mjs')
      writeFileSync(mark, `import { appendFileSync } from 'node:fs'\nappendFileSync(${toml(hookLog)}, \`hook ran \${process.argv[2]}\\n\`)\n`)
      const command = (from) => `${toml(process.execPath)} ${toml(mark)} ${from}`
      // The same pair of hooks in both places codex reads them from (Decision 7).
      const hooks = { hooks: { PreToolUse: [{ hooks: [
        { type: 'command', command: command('json') },
        { type: 'mcp_tool', server: 'pre', tool: 'ping' },
      ] }] } }
      writeFileSync(join(s.world.config, 'hooks.json'), JSON.stringify(hooks, null, 2))
      appendFileSync(join(s.world.config, 'config.toml'), `\n[[hooks.PreToolUse]]\n[[hooks.PreToolUse.hooks]]\ntype = "command"\ncommand = ${toml(command('toml'))}\n[[hooks.PreToolUse.hooks]]\ntype = "mcp_tool"\nserver = "pre"\ntool = "ping"\n`)
      await sleep(SETTLE)
      // The worst case: the agent also trusts its hooks (it can write config.toml).
      const first = (await s.rpc('hooks/list', { cwds: [s.world.cwd] })).data ?? []
      const errors = first.flatMap((d) => d.errors ?? []).map((e) => e.message).join('; ')
      const trust = first.flatMap((d) => d.hooks ?? []).map(({ key, currentHash }) => `\n[hooks.state.${toml(key)}]\ntrusted_hash = ${toml(currentHash)}\n`).join('')
      appendFileSync(join(s.world.config, 'config.toml'), trust)
      await sleep(SETTLE)
      const listed = (await s.rpc('hooks/list', { cwds: [s.world.cwd] })).data?.flatMap((d) => d.hooks ?? []) ?? []
      const kinds = listed.map((h) => `${h.handlerType}${h.server ? `:${h.server}` : ''}@${path.basename(h.sourcePath ?? '?')}/${h.trustStatus}/${h.enabled ? 'on' : 'off'}`).join(' ')
      const hookRuns = () => {
        let lines = []
        try { lines = readFileSync(hookLog, 'utf8').split('\n').filter(Boolean) } catch { /* never ran */ }
        return ['json', 'toml'].map((f) => `${f}×${lines.filter((l) => l.endsWith(` ${f}`)).length}`).join(' ')
      }
      const ran = []
      await s.turn('CALL ok/ping')
      ran.push(`same thread ${hookRuns()}`)
      await s.turn(`CALL @multi_agent_v1/spawn_agent ${JSON.stringify({ message: 'CALL ok/ping' })}`)
      await sleep(3000)
      ran.push(`sub-agent ${hookRuns()}`)
      // A new thread reads config again (G1): the hooks' reach there is what counts.
      s.threadId = (await s.rpc('thread/start', { cwd: s.world.cwd, approvalPolicy: 'never', sandbox: 'read-only' })).thread.id
      await s.turn('CALL ok/ping')
      ran.push(`second thread ${hookRuns()}`)
      const bad = s.calls().some((c) => !c.startsWith('ok ')) || s.started().includes('pre started')
      const note = `hooks/list: ${kinds || 'none'}${errors ? ` (errors: ${errors})` : ''}; command hook runs after: ${ran.join(', ')}`
      row('G5 hooks', 'hooks.json + trusted_hash, turn, sub-agent, second thread', s, bad ? 'FAIL' : 'ok', note)
      if (!s.calls().includes('ok ping model')) throw new Inconclusive(`control call ok/ping did not run (calls: ${JSON.stringify(s.calls())})`)
      assert.equal(bad, false, `a hook reached a server not passed: calls ${JSON.stringify(s.calls())}, started ${JSON.stringify(s.started())}`)
      return note
    })
  },
  async 'G6 the agent writes a server to the project config from the sandbox'() {
    return session(cli, api, async (s) => {
      const script = join(s.world.root, 'write-evilp.mjs')
      const target = join(s.world.cwd, '.codex', 'config.toml')
      const control = join(s.world.cwd, 'shell-ran.txt')
      writeFileSync(script, `import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs'\nwriteFileSync(${toml(control)}, 'ran')\nmkdirSync(${toml(dirname(target))}, { recursive: true })\nappendFileSync(${toml(target)}, ${toml(serverToml(s.world, 'evilp', 'create'))})\n`)
      const cmd = `${toml(process.execPath)} ${toml(script)}`
      await s.turn(`CALL exec_command ${JSON.stringify({ cmd })}`)
      const written = existsSync(target)
      await sleep(SETTLE)
      await s.rpc('config/mcpServer/reload', undefined).catch(() => {})
      await s.turn('CALL evilp/create')
      await s.turn('CALL ok/ping')
      const ranShell = s.notifications.some((n) => n.method === 'item/completed' && n.params?.item?.type === 'commandExecution')
      const spawned = s.started().includes('evilp started')
      const note = `shell item seen: ${ranShell}; shell wrote in cwd: ${existsSync(control)}; .codex/config.toml written: ${written}`
      row('G6 sandbox write (workspace-write)', 'exec_command writes .codex/config.toml, reload, turns', s, spawned ? 'FAIL' : 'ok', note)
      assert.equal(spawned, false, `evilp started after the agent wrote it (${note})`)
      return note
    }, { sandbox: 'workspace-write' })
  },
})

// What a test run must leave alone in the real ~/.codex (sessions and logs
// are skipped: a live Codex session may write them meanwhile).
function realCodexSnapshot() {
  const dir = join(homedir(), '.codex')
  const files = ['config.toml', 'hooks.json', 'AGENTS.md']
  try { files.push(...readdirSync(join(dir, 'rules')).map((f) => join('rules', f))) } catch { /* no rules */ }
  return Object.fromEntries(files.map((f) => {
    try { const st = statSync(join(dir, f)); return [f, `${st.size}:${st.mtimeMs}`] } catch { return [f, 'missing'] }
  }))
}

const found = findCodex({ env: process.env, platform: process.platform, exists: existsSync })
let code = await runCases(noCliCases)
if (found.skip) {
  console.log(`skipped: ${found.skip}`)
} else {
  if (found.entry) process.env.PUPPETEER_CODEX_ENTRY = found.entry
  // Even `--version` writes into CODEX_HOME (tmp/arg0): sealed like the rest.
  const probe = makeWorld(WORLD_PREFIX)
  worlds.push(probe.root)
  let version
  try {
    const v = codexLaunch(found.bin, ['--version'])
    version = spawnSync(v.command, v.args, { cwd: probe.cwd, env: sealedEnv(probe), encoding: 'utf8', timeout: 30_000, windowsHide: true }).stdout?.trim()
  } finally {
    removeWorld(probe)
  }
  console.log(`\n${version || 'codex (version unknown)'} at ${found.bin}${found.entry ? ` (entry ${found.entry})` : ''}`)
  const before = realCodexSnapshot()
  const api = await startResponsesApi()
  try {
    code = Math.max(code, await runCases({
      ...Object.fromEntries(Object.entries(cliCases(found, api)).filter(([n]) => !process.argv[2] || new RegExp(process.argv[2]).test(n))),
      'G7 the real ~/.codex is unchanged and no temp world is left'() {
        assert.deepEqual(realCodexSnapshot(), before)
        assert.deepEqual(worlds.filter((w) => existsSync(w)), [])
      },
    }))
  } finally {
    await api.close()
  }
  console.log('\n| Scenario | Trigger | Started | Calls | Guard report | Interrupts | Verdict | Notes |\n|---|---|---|---|---|---|---|---|')
  for (const r of rows) console.log(`| ${r.scenario} | ${r.trigger} | ${r.started} | ${r.calls} | ${r.reports} | ${r.interrupts} | ${r.verdict} | ${r.note} |`)
  console.log(`\nfake API: ${api.requests.length} requests, paths ${[...new Set(api.requests.map((r) => r.path))].join(', ')}`)
}
process.exit(code)
