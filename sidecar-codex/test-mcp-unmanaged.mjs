// A normal Codex session loads and calls only the MCP servers Puppeteer passed
// (mcp-guard.mjs): every server of codex's own config that was not passed is
// turned off before start, ChatGPT apps and plugins are off, the session
// refuses to start when that config cannot be listed, and a call to a server
// that was not passed is reported and interrupts the turn.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, existsSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { disableServerArgs, forwardedServerNames, mcpCallGuard } from './mcp-guard.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')
const PMS = { pms: { type: 'stdio', command: 'pms-server' } }

// One session on the fixture: `extra` env on top. Once ready it sends a prompt
// and closes input after the result (`prompt`), or closes input at once. Resolves with its messages, exit code and the
// fixture's log (argv of app-server + every client request).
function run(extra, { prompt = false } = {}) {
  const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-mcp-'))
  const log = join(work, 'fixture.jsonl')
  const env = { ...process.env, PUPPETEER_PERMISSION_MODE: 'bypassPermissions', PUPPETEER_CODEX_PATH: fixture, PUPPETEER_FIXTURE_LOG: log, ...extra }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC']) {
    if (!(k in extra)) delete env[k]
  }
  if (!('PUPPETEER_CODEX_MCP' in extra)) delete env.PUPPETEER_CODEX_MCP
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], { cwd: work, stdio: ['pipe', 'pipe', 'pipe'], env })
    const messages = []
    let buf = ''
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        messages.push(msg)
        if (msg.type === '_puppeteer_ready') {
          if (prompt) child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
          else child.stdin.end()
        }
        if (msg.type === 'result') setTimeout(() => child.stdin.end(), 100)
      }
    })
    child.stdin.on('error', () => {})
    const timer = setTimeout(() => child.kill('SIGKILL'), 10_000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      const entries = existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []
      const start = entries.find((e) => e.argv)
      resolve({ code, messages, argv: start?.argv ?? null, start, requests: entries.filter((e) => e.method) })
    })
  })
}

const flags = (argv) => argv.filter((a, i) => argv[i - 1] === '-c')
const blocked = (messages) => messages.filter((m) => m.type === '_puppeteer_mcp_blocked').map(({ server, source, reason }) => ({ server, source, reason }))

// The pure parts.
const stdio = (name) => ({ name, type: 'stdio' })
assert.deepEqual(disableServerArgs([stdio('user_server'), stdio('pms')], new Set(['pms'])), [
  '-c', 'mcp_servers.user_server.enabled=false', '-c', 'mcp_servers.user_server.command="puppeteer-mcp-disabled"',
])
// Each transport gets a placeholder of its own kind (a project server's flag table stays valid when codex
// reloads its config without the project layer); an unknown one is only turned off.
assert.deepEqual(disableServerArgs([{ name: 'web', type: 'streamable_http' }, { name: 'odd', type: 'sse' }, { name: 'bare', type: null }, { name: 'proto', type: '__proto__' }]), [
  '-c', 'mcp_servers.web.enabled=false', '-c', 'mcp_servers.web.url="http://127.0.0.1:9/puppeteer-mcp-disabled"',
  '-c', 'mcp_servers.odd.enabled=false', '-c', 'mcp_servers.bare.enabled=false', '-c', 'mcp_servers.proto.enabled=false',
])
// A name `-c` cannot address is not skipped (codex would load it): it throws.
for (const name of ['bad.name', 'with space']) {
  assert.throws(() => disableServerArgs([stdio('user_server'), stdio(name)], new Set(['pms'])), (e) => e.message.includes(`MCP server "${name}" whose name Puppeteer cannot turn off`))
}
assert.deepEqual([...forwardedServerNames(['-c', 'mcp_servers.pms.tool_timeout_sec=60', '-c', 'mcp_servers.pms.command="x"', '-c', 'mcp_servers.web.url="https://h"', '-c', 'mcp_servers.half.args=["a"]'])], ['pms', 'web'])
{
  const reports = []
  let interrupts = 0
  const guard = mcpCallGuard(new Set(['pms']), { report: (b) => reports.push(b), interrupt: () => interrupts++ })
  const call = (id, server) => ({ item: { id, type: 'mcpToolCall', server, tool: 't' } })
  guard('item/started', call('m1', 'user_server'))
  guard('item/completed', call('m1', 'user_server'))
  guard('item/started', call('m2', 'pms'))
  guard('item/started', call('m3', 'other'))
  guard('item/started', { item: { id: 'c1', type: 'commandExecution' } })
  guard('mcpServer/startupStatus/updated', { name: 'policy', status: 'starting' })
  guard('mcpServer/startupStatus/updated', { name: 'policy', status: 'ready' })
  guard('mcpServer/startupStatus/updated', { name: 'pms', status: 'starting' })
  assert.deepEqual(reports, [
    { server: 'user_server', source: 'codex', reason: 'call' },
    { server: 'other', source: 'codex', reason: 'call' },
    { server: 'policy', source: 'codex', reason: 'loaded' },
  ])
  assert.equal(interrupts, 2, 'each blocked call interrupts once')
}
console.log('ok   pure parts: disable args, forwarded names, call guard')

// Before start: codex's own server is off, the passed one is forwarded, apps, plugins and server installers off.
{
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify(PMS) })
  assert.equal(r.code, 0, JSON.stringify(r.messages.filter((m) => m.type === '_puppeteer_error')))
  const f = flags(r.argv)
  assert.ok(f.includes('mcp_servers.user_server.enabled=false'), f.join(' '))
  assert.ok(f.includes('mcp_servers.pms.command="pms-server"'), f.join(' '))
  assert.ok(!f.includes('mcp_servers.pms.enabled=false'))
  for (const feature of ['apps', 'plugins', 'remote_plugin', 'skill_mcp_dependency_install', 'tool_suggest']) {
    assert.ok(f.includes(`features.${feature}=false`), `${feature}: ${f.join(' ')}`)
  }
  assert.equal(r.argv.at(-1), 'app-server')
  assert.deepEqual(blocked(r.messages), [])
}
// No server passed: codex's own are still off.
{
  const r = await run({})
  assert.equal(r.code, 0)
  assert.ok(flags(r.argv).includes('mcp_servers.user_server.enabled=false'))
}
// The transport codex lists decides the placeholder; every server is off whatever its transport.
{
  const r = await run({ PUPPETEER_FIXTURE_MCP_LIST: 'typed' })
  assert.equal(r.code, 0)
  const f = flags(r.argv)
  for (const name of ['user_server', 'web_srv', 'odd_srv', 'bare_srv']) assert.ok(f.includes(`mcp_servers.${name}.enabled=false`), `${name}: ${f.join(' ')}`)
  assert.ok(f.includes('mcp_servers.user_server.command="puppeteer-mcp-disabled"'), f.join(' '))
  assert.ok(f.includes('mcp_servers.web_srv.url="http://127.0.0.1:9/puppeteer-mcp-disabled"'), f.join(' '))
  assert.ok(!f.some((a) => /^mcp_servers\.(odd_srv|bare_srv)\.(command|url)=/.test(a)), f.join(' '))
}
// A passed server named like one of codex's own stays on (the passed config wins).
{
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify({ user_server: { type: 'stdio', command: 'mine' } }) })
  assert.ok(!flags(r.argv).includes('mcp_servers.user_server.enabled=false'))
}
console.log('ok   normal session turns off every codex server it was not passed, plus apps, plugins and server installers')

// An HTTP server with secret headers goes through the app's proxy (AU-09):
// codex gets the name of the env var holding the run's proxy credential, never
// a header value, and an old config's headers helper never runs.
{
  const marker = join(tmpdir(), `puppeteer-codex-helper-ran-${process.pid}`)
  const web = {
    type: 'http',
    url: 'http://127.0.0.1:1/mcp/s1/',
    env_http_headers: { 'X-Puppeteer-Proxy': 'PUPPETEER_PROXY_TOKEN', 'Bad Header': 'X', 'X-Evil': 'A=B' },
    puppeteer_headers_helper: [process.execPath, '-e', `require('fs').writeFileSync(${JSON.stringify(marker)}, ''); console.log('{"Authorization":"Bearer leaked-FIXTURE"}')`],
  }
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify({ web }), PUPPETEER_PROXY_TOKEN: 'cred-FIXTURE' })
  assert.equal(r.code, 0, JSON.stringify(r.messages.filter((m) => m.type === '_puppeteer_error')))
  const f = flags(r.argv)
  assert.ok(f.includes('mcp_servers.web.url="http://127.0.0.1:1/mcp/s1/"'), f.join(' '))
  assert.ok(f.includes('mcp_servers.web.env_http_headers={"X-Puppeteer-Proxy"="PUPPETEER_PROXY_TOKEN"}'), f.join(' '))
  assert.ok(!r.argv.join(' ').includes('cred-FIXTURE') && !r.argv.join(' ').includes('leaked-FIXTURE'), r.argv.join(' '))
  assert.equal(existsSync(marker), false, 'no headers helper runs')
  assert.deepEqual(r.start.mcpEnv, [], 'no header value in codex env')
  assert.equal(r.start.proxyToken, true, 'codex inherits the credential env the ref names')
}
// The built-in Google server (stdio) gets the credential by name too: codex
// forwards `env_vars` from its own env, so no value is on its argv.
{
  const google = { type: 'stdio', command: 'node', args: ['google.mjs'], env: { PUPPETEER_PROXY_URL: 'http://127.0.0.1:1' }, env_vars: ['PUPPETEER_PROXY_TOKEN', 'bad name', 7] }
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify({ google }), PUPPETEER_PROXY_TOKEN: 'cred-FIXTURE' })
  assert.equal(r.code, 0)
  const f = flags(r.argv)
  assert.ok(f.includes('mcp_servers.google.env_vars=["PUPPETEER_PROXY_TOKEN"]'), f.join(' '))
  assert.ok(!r.argv.join(' ').includes('cred-FIXTURE'), r.argv.join(' '))
}
console.log('ok   secret-header servers reach codex as an env ref to the proxy credential, no helper, no value')

// Fail-closed: codex's list unreadable → no session.
for (const mode of ['fail', 'garbage', 'object']) {
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify(PMS), PUPPETEER_FIXTURE_MCP_LIST: mode })
  const err = r.messages.find((m) => m.type === '_puppeteer_error')
  assert.ok(err && /^Refusing to start a codex session/.test(err.error), `${mode}: ${JSON.stringify(r.messages)}`)
  assert.equal(r.code, 1, `${mode}: exit code`)
  assert.equal(r.argv, null, `${mode}: codex app-server was started`)
}
console.log('ok   normal session refuses to start when codex servers cannot be listed')

// Fail-closed: a codex server whose name cannot be turned off (`[mcp_servers."my.srv"]`) → no session.
{
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify(PMS), PUPPETEER_FIXTURE_MCP_LIST: 'quoted' })
  const err = r.messages.find((m) => m.type === '_puppeteer_error')
  assert.ok(err && /^Refusing to start a codex session: codex config has MCP server "my\.srv" whose name Puppeteer cannot turn off/.test(err.error), JSON.stringify(r.messages))
  assert.equal(r.code, 1)
  assert.equal(r.argv, null, 'codex app-server was started')
}
// Only codex's own (unmanaged) names count: a passed server with such a name does not stop the session.
{
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify({ 'my.srv': { type: 'stdio', command: 'mine' } }) })
  assert.equal(r.code, 0, JSON.stringify(r.messages.filter((m) => m.type === '_puppeteer_error')))
  assert.ok(flags(r.argv).includes('mcp_servers.user_server.enabled=false'))
}
console.log('ok   normal session refuses to start when a codex server name cannot be turned off')

// Runtime: a call to a server not passed is reported and interrupts the turn;
// a passed server's call goes on.
{
  const note = (method, params) => ({ method, params: { threadId: 'fixture-thread', turnId: 'fixture-turn', ...params } })
  const call = (id, server) => ({ id, type: 'mcpToolCall', server, tool: 'list', status: 'inProgress', arguments: {}, result: null, error: null })
  const script = [
    { method: 'mcpServer/startupStatus/updated', params: { name: 'policy_server', status: 'starting' } },
    note('item/started', { item: call('m1', 'pms') }),
    note('item/started', { item: call('m2', 'user_server') }),
    // The turn runs on until something interrupts it.
    { hold: true },
  ]
  const r = await run({ PUPPETEER_CODEX_MCP: JSON.stringify(PMS), PUPPETEER_FIXTURE_ITEMS: JSON.stringify(script) }, { prompt: true })
  assert.deepEqual(blocked(r.messages), [
    { server: 'policy_server', source: 'codex', reason: 'loaded' },
    { server: 'user_server', source: 'codex', reason: 'call' },
  ])
  const interrupts = r.requests.filter((e) => e.method === 'turn/interrupt')
  assert.equal(interrupts.length, 1, JSON.stringify(r.requests.map((e) => e.method)))
  assert.deepEqual(interrupts[0].params, { threadId: 'fixture-thread', turnId: 'fixture-turn' })
}
console.log('ok   a call to a server not passed is reported and interrupts the turn')
