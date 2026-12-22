import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { delimiter, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { encodeFrame, FRAME } from '../sidecar-proxy/relay.mjs'

const work = mkdtempSync(join(tmpdir(), 'pp-gh-'))
const fixture = join(work, 'codex.mjs')
const launchFile = join(work, 'launch.json')
const rpcFile = join(work, 'rpc.ndjson')
const shimDir = fileURLToPath(new URL('../sidecar-proxy', import.meta.url))
const endpoint = process.platform === 'win32' ? '\\\\.\\pipe\\pp-gh-' + process.pid : join(work, 'broker.sock')
const observed = []
const server = createServer(conn => {
  conn.once('data', data => {
    const req = JSON.parse(data.toString().split('\n')[0])
    observed.push(req)
    if (req.argv[0] === 'auth') {
      conn.end('{"decision":"deny","reason":"denied by fixture policy"}\n')
      return
    }
    conn.end(Buffer.concat([
      Buffer.from('{"decision":"allow"}\n'),
      encodeFrame(FRAME.STDOUT, req.project_id + '\n'),
      encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}'),
    ]))
  })
})
const env = {
  ...process.env, PATH: [shimDir, process.env.PATH].join(delimiter),
  PUPPETEER_CODEX_PATH: fixture, PUPPETEER_FRAMING_RPC_OUT: rpcFile,
  PUPPETEER_BROKER_SOCK: endpoint, PUPPETEER_PROJECT_PATH: work,
  CODEX_HOME: join(work, 'codex-home'),
}
for (const key of ['PUPPETEER_CODEX_MCP', 'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION']) delete env[key]

function launchConfig(runEnv) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [fileURLToPath(new URL('./index.mjs', import.meta.url))], {
      cwd: work, env: runEnv, stdio: ['pipe', 'pipe', 'inherit'], timeout: 8000,
    })
    const lines = createInterface({ input: child.stdout })
    let ready = false
    lines.on('line', line => {
      const event = JSON.parse(line)
      if (event.type === '_puppeteer_ready') {
        ready = true
        child.stdin.end()
      }
    })
    child.on('error', reject)
    child.on('close', () => {
      if (!ready) return reject(new Error('Codex fixture did not become ready'))
      resolve(JSON.parse(readFileSync(launchFile, 'utf8')))
    })
  })
}

function callMcp(config, runEnv) {
  return new Promise((resolve, reject) => {
    const child = spawn(config.command, config.args, {
      cwd: work, env: Object.fromEntries(config.env_vars.map(k => [k, runEnv[k]])),
      stdio: ['pipe', 'pipe', 'inherit'], timeout: 8000,
    })
    const lines = createInterface({ input: child.stdout })
    const replies = new Map()
    lines.on('line', line => {
      const msg = JSON.parse(line)
      replies.set(msg.id, msg.result)
      if (replies.size === 3) child.stdin.end()
    })
    child.on('error', reject)
    child.on('close', code => {
      if (code !== 0 || replies.size !== 3) return reject(new Error('GitHub MCP call did not finish'))
      resolve(replies)
    })
    const send = (id, method, params) => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
    send(1, 'tools/list')
    send(2, 'tools/call', { name: 'gh', arguments: { argv: ['api', 'user', '--jq', '.login'] } })
    send(3, 'tools/call', { name: 'gh', arguments: { argv: ['auth', 'token'], account: 'work' } })
  })
}

try {
  await new Promise(resolve => server.listen(endpoint, resolve))
  const existingFixture = new URL('./test-fixture-framing.mjs', import.meta.url)
  writeFileSync(fixture, `
    import { writeFileSync } from 'node:fs'
    if (process.argv[2] === 'mcp' && process.env.PUPPETEER_RESUME_SESSION) {
      console.log(JSON.stringify([{ name: 'puppeteer_github', transport: { type: 'streamable_http' } }]))
      process.exit(0)
    }
    if (process.argv[2] !== 'mcp') writeFileSync(${JSON.stringify(launchFile)}, JSON.stringify(process.argv.slice(2)))
    await import(${JSON.stringify(existingFixture.href)})
  `)
  for (const [project, resume] of [['fresh-project', false], ['resumed-project', true]]) {
    writeFileSync(rpcFile, '')
    const runEnv = {
      ...env, PUPPETEER_PROJECT_ID: project, PUPPETEER_RUN_ID: project + '-run',
      PUPPETEER_BROKER_AUTH: 'fake-run-secret-' + project,
      ...(resume ? { PUPPETEER_RESUME_SESSION: 'existing-thread' } : {}),
    }
    const args = await launchConfig(runEnv)
    const rpc = readFileSync(rpcFile, 'utf8').trim().split('\n').map(JSON.parse)
    assert.ok(rpc.some(r => r.method === (resume ? 'thread/resume' : 'thread/start')))
    assert.ok(args.includes('allow_login_shell=false'), 'the brokered PATH must survive Codex shell startup')
    assert.ok(!args.some(arg => arg.includes('network_access') || arg.includes(runEnv.PUPPETEER_BROKER_AUTH)))
    const prefix = resume ? 'mcp_servers.puppeteer_github_2.' : 'mcp_servers.puppeteer_github.'
    if (resume) assert.ok(args.includes('mcp_servers.puppeteer_github.enabled=false'))
    const config = Object.fromEntries(args.filter(arg => arg.startsWith(prefix))
      .map(arg => arg.slice(prefix.length).split(/=(.*)/s, 2))
      .map(([key, value]) => [key, JSON.parse(value)]))
    const replies = await callMcp(config, runEnv)
    assert.deepEqual(replies.get(1).tools.map(tool => tool.name), ['gh', 'git'])
    assert.equal(replies.get(2).content[0].text.trim(), project)
    assert.equal(replies.get(3).isError, true)
    assert.match(replies.get(3).content[0].text, /denied by fixture policy/)
    const requests = observed.filter(req => req.project_id === project)
    assert.equal(requests.length, 2)
    for (const request of requests) {
      assert.equal(request.tool, 'gh')
      assert.equal(request.run_id, runEnv.PUPPETEER_RUN_ID)
      assert.equal(request.run_secret, runEnv.PUPPETEER_BROKER_AUTH)
    }
    assert.equal(requests.find(req => req.argv[0] === 'api').account, null)
    assert.equal(requests.find(req => req.argv[0] === 'auth').account, 'work')
  }
  const toolLess = await launchConfig({
    ...env, PUPPETEER_CODEX_NO_TOOLS: '1', PUPPETEER_PROJECT_ID: 'probe',
    PUPPETEER_RUN_ID: 'probe-run', PUPPETEER_BROKER_AUTH: 'fake-probe-secret',
  })
  assert.ok(!toolLess.some(arg => arg.includes('puppeteer_github')))
  console.log('ok   fresh and resumed Codex sessions route gh to the run broker, and tool-less sessions omit it')
} finally {
  await new Promise(resolve => server.close(resolve))
  rmSync(work, { recursive: true, force: true })
}
