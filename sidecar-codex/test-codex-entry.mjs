// An npm-installed codex on Windows is `codex.cmd`, which node refuses to spawn
// without a shell. The host then sets PUPPETEER_CODEX_ENTRY (the shim's JS
// entry) and both codex spawns — `codex mcp list --json` and the app-server —
// must run it with node instead of the shim. Here the shim path does not exist
// at all, so only the entry can make the run start.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { configuredMcpServers } from './mcp-guard.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')
const shim = join(mkdtempSync(join(tmpdir(), 'puppeteer codex entry ')), 'codex.cmd')

let mcpOk = false
let mcpError = null
process.env.PUPPETEER_CODEX_ENTRY = fixture
try {
  const servers = configuredMcpServers(shim, tmpdir())
  mcpOk = servers.length === 1 && servers[0].name === 'user_server'
} catch (e) {
  mcpError = e.message
}
delete process.env.PUPPETEER_CODEX_ENTRY

function run() {
  return new Promise((resolve) => {
    const log = join(mkdtempSync(join(tmpdir(), 'puppeteer-codex-entry-log-')), 'fixture.jsonl')
    const env = { ...process.env, PUPPETEER_CODEX_PATH: shim, PUPPETEER_CODEX_ENTRY: fixture, PUPPETEER_FIXTURE_LOG: log }
    delete env.PUPPETEER_RESUME_SESSION
    const child = spawn(process.execPath, [join(here, 'index.mjs')], {
      cwd: mkdtempSync(join(tmpdir(), 'puppeteer-codex-entry-')),
      stdio: ['pipe', 'pipe', 'pipe'],
      env,
    })
    const timer = setTimeout(() => { child.kill('SIGKILL'); resolve({ closed: null, code: 'timeout', argv: null }) }, 15_000)
    let buf = ''
    let closed = null
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString()
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl).trim()
        buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        if (msg.type === '_puppeteer_ready') child.stdin.end()
        if (msg.type === '_puppeteer_closed') closed = msg
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      const argv = existsSync(log) ? JSON.parse(readFileSync(log, 'utf8').split('\n')[0]).argv : null
      resolve({ closed, code, argv })
    })
  })
}

const session = await run()
const sessionOk = session.closed?.code === 0 && session.code === 0 && session.argv?.at(-1) === 'app-server'

const pass = mcpOk && sessionOk
console.log(JSON.stringify({ mcpOk, mcpError, session, pass }))
process.exit(pass ? 0 : 1)
