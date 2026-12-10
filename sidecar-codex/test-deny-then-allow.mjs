// Regression test: denying a Codex command must not mark a later, allowed run of
// the same command as "Rejected". The deny's entry in the declined set used to
// survive its own item (the `status === 'declined'` check short-circuited the
// delete), so the next run of that command text showed as rejected although it ran.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-deny-allow-'))
const marker = join(work, 'RAN')
// Strip ambient Puppeteer runtime vars so the test is deterministic no matter who
// runs it (PUPPETEER_RESUME_SESSION would make the sidecar attempt `thread/resume`,
// which the fixture does not serve).
const childEnv = { ...process.env }
for (const k of Object.keys(childEnv)) if (k === 'PUPPETEER_RESUME_SESSION' || k.startsWith('PUPPETEER_FIXTURE_')) delete childEnv[k]
const child = spawn('node', [join(here, 'index.mjs')], {
  cwd: work,
  stdio: ['pipe', 'pipe', 'pipe'],
  env: {
    ...childEnv,
    PUPPETEER_PERMISSION_MODE: 'default',
    // Stay open after the first turn so the second prompt runs in the same sidecar.
    PUPPETEER_CODEX_KEEP_OPEN: '1',
    PUPPETEER_CODEX_PATH: fixture,
    PUPPETEER_DENY_TEST_MARKER: marker,
  },
})

let turn = 1
const results = { 1: null, 2: null }
let buffer = ''
let finished = false

function finish() {
  if (finished) return
  finished = true
  try { child.kill() } catch {}
  const commandRan = existsSync(marker)
  const [first, second] = [results[1], results[2]]
  const pass =
    first?.is_error === true && /Rejected by user/.test(first.content) &&
    second?.is_error === false && !/Rejected by user/.test(second.content) &&
    commandRan
  console.log(JSON.stringify({ turn1: first, turn2: second, commandRan, pass }))
  process.exit(pass ? 0 : 1)
}

child.stdout.on('data', (chunk) => {
  buffer += chunk.toString()
  let newline
  while ((newline = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, newline).trim()
    buffer = buffer.slice(newline + 1)
    if (!line) continue
    let message
    try { message = JSON.parse(line) } catch { continue }
    if (message.type === '_puppeteer_permission_request') {
      child.stdin.write(JSON.stringify({
        type: 'permission_response',
        requestId: message.requestId,
        decision: turn === 1 ? 'deny' : 'allow',
        origin: 'local',
      }) + '\n')
    }
    if (message.type === '_puppeteer_error') console.error(message.error)
    if (message.type === 'user') {
      for (const item of message.message?.content ?? []) {
        if (item.type === 'tool_result') results[turn] = { is_error: item.is_error, content: String(item.content) }
      }
    }
    if (message.type === 'result') {
      if (turn === 1) {
        turn = 2
        child.stdin.write(JSON.stringify({ type: 'prompt', text: 'Run the fixture command again.' }) + '\n')
      } else {
        finish()
      }
    }
  }
})

child.stderr.on('data', (chunk) => process.stderr.write(chunk))
child.on('exit', finish)
child.stdin.write(JSON.stringify({ type: 'prompt', text: 'Run the fixture command.' }) + '\n')
setTimeout(finish, 15_000)
