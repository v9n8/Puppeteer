// The real sidecar ending a one-prompt session while Puppeteer reads slowly.
// A pipe write is asynchronous on macOS and Linux: exiting right after the last
// write dropped what was still queued, `_puppeteer_closed` and the turn result
// included. Also: a big command output and a big edit diff go out capped, and a
// reader that closes the pipe does not leave the sidecar hanging.
// The slow reader resumes on a timer, never on more output, so a synchronous
// writer (Windows) that blocks until it reads cannot deadlock the test.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))
const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-exit-drain-'))
const checks = {}
function check(name, fn) {
  try { fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

const T = 'fixture-thread'
const turnId = 'fixture-turn'
const completed = (item) => ({ method: 'item/completed', params: { threadId: T, turnId, item } })
// 2 MB in one line: far more than a pipe buffer holds.
const bigText = 'w'.repeat(2 * 1024 * 1024)
const script = [
  completed({ id: 'c1', type: 'commandExecution', command: 'make', commandActions: [], status: 'completed', aggregatedOutput: 'o'.repeat(100_000), exitCode: 0 }),
  completed({ id: 'f1', type: 'fileChange', status: 'completed', changes: [{ path: 'a.txt', kind: 'update', diff: 'd'.repeat(100_000) }] }),
  completed({ id: 'a1', type: 'agentMessage', text: bigText, phase: 'final_answer', memoryCitation: null }),
]
const itemsFile = join(work, 'items.json')
writeFileSync(itemsFile, JSON.stringify(script))

const env = {
  ...process.env,
  PUPPETEER_PERMISSION_MODE: 'default',
  PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
  PUPPETEER_FIXTURE_ITEMS_FILE: itemsFile,
}
for (const k of ['PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_FIXTURE_ITEMS', 'PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC']) delete env[k]

// `onStdout(child)` sets up the reader; resolves with the exit code ('timeout'
// after `limitMs`), the raw output and the time from spawn to exit.
function run(onStdout, limitMs) {
  return new Promise((resolve) => {
    const started = Date.now()
    const child = spawn('node', [join(here, 'index.mjs')], { cwd: work, stdio: ['pipe', 'pipe', 'pipe'], env })
    // Queued until the session is up.
    child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
    child.stderr.resume()
    let buf = ''
    let code = null
    let pending = 2
    const done = () => { if (--pending === 0) { clearTimeout(timer); resolve({ code, buf, ms: Date.now() - started }) } }
    const timer = setTimeout(() => { child.kill('SIGKILL'); resolve({ code: 'timeout', buf, ms: Date.now() - started }) }, limitMs)
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', (d) => { buf += d })
    child.stdout.on('close', done)
    child.on('exit', (c) => { code = c; done() })
    onStdout(child)
  })
}
const parse = (buf) => buf.split('\n').filter(Boolean).map((l) => { try { return JSON.parse(l) } catch { return { unparsed: l.length } } })

// Slow reader: nothing read for the first 2.5 s (the turn ends well before),
// then everything.
let slow, closing
try {
  slow = await run((child) => {
    child.stdout.pause()
    setTimeout(() => child.stdout.resume(), 2500)
  }, 20_000)
  // The reader closes the pipe after its first chunk: the sidecar still exits
  // (EPIPE handler, or the hard limit), never hangs.
  closing = await run((child) => {
    child.stdout.once('data', () => child.stdout.destroy())
  }, 20_000)
} finally {
  // items.json alone is 2.3 MB.
  rmSync(work, { recursive: true, force: true })
}
const lines = parse(slow.buf)

check('slow reader: last line is _puppeteer_closed', () => {
  assert.notEqual(slow.code, 'timeout')
  assert.equal(slow.code, 0)
  assert.equal(lines.at(-1)?.type, '_puppeteer_closed', `last line: ${JSON.stringify(lines.at(-1))?.slice(0, 200)}`)
  assert.deepEqual(lines.at(-1), { type: '_puppeteer_closed', code: 0, signal: null })
  assert.equal(lines.filter((m) => m.type === '_puppeteer_closed').length, 1)
  assert.ok(lines.some((m) => m.type === 'result'), 'no result line')
  const text = lines.find((m) => m.type === 'assistant' && m.message?.content?.some((b) => b.type === 'text'))
  assert.equal(text?.message.content.find((b) => b.type === 'text').text, bigText, 'the 2 MB message is cut or missing')
  assert.ok(!lines.some((m) => m.unparsed), 'a torn line')
})

check('big commandExecution and fileChange are capped in the stream', () => {
  const blocks = lines.flatMap((m) => (Array.isArray(m.message?.content) ? m.message.content : []))
  const result = blocks.find((b) => b.type === 'tool_result' && b.tool_use_id === 'c1')
  assert.equal(result?.content, `${'o'.repeat(30_000)}\n…truncated 70000 chars`)
  const edit = blocks.find((b) => b.type === 'tool_use' && b.id === 'f1')
  assert.equal(edit?.name, 'Edit')
  assert.equal(edit.input.changes[0].path, 'a.txt')
  assert.equal(edit.input.changes[0].kind, 'update')
  assert.equal(edit.input.changes[0].diff, `${'d'.repeat(30_000)}\n…truncated 70000 chars`)
  assert.equal(edit.input.status, 'completed')
})

check('reader closes pipe: exits within 8 s', () => {
  assert.notEqual(closing.code, 'timeout')
  assert.ok(closing.ms < 8000, `exited after ${closing.ms} ms`)
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, slow: { code: slow.code, lines: lines.length, ms: slow.ms }, closing: { code: closing.code, ms: closing.ms }, pass }))
process.exit(pass ? 0 : 1)
