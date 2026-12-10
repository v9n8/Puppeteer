// The sidecar decodes its three byte streams as UTF-8 across chunk boundaries:
// a multi-byte char split between two chunks must arrive whole, never as
// U+FFFD. Every byte offset inside PAYLOAD is tried on
//  - stdin (broker → sidecar): the prompt text reaches turn/start intact;
//  - codex stdout: each agentMessage delta streams out intact;
//  - codex stderr: each line is logged intact.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-utf8.mjs')
// Same as the fixture's: 3-byte CJK, a 4-byte emoji, precomposed and combining Vietnamese.
const PAYLOAD = '日本語テスト 🎉 Tiếng Việt / Vie\u0323\u0302t'
const GAP_MS = 15
const offsets = Buffer.byteLength(PAYLOAD) - 1
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-utf8-'))
const rpcOut = join(work, 'rpc.ndjson')
const child = spawn('node', [join(here, 'index.mjs')], {
  cwd: work,
  stdio: ['pipe', 'pipe', 'pipe'],
  env: { ...process.env, PUPPETEER_PERMISSION_MODE: 'default', PUPPETEER_CODEX_PATH: fixture, PUPPETEER_UTF8_RPC_OUT: rpcOut },
})
const deltas = []
const logs = []
let buf = ''
child.stdout.setEncoding('utf8')
child.stdout.on('data', (d) => {
  buf += d
  let nl
  while ((nl = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
    let m
    try { m = JSON.parse(line) } catch { continue }
    if (m.type === 'stream_event' && m.event?.delta?.type === 'text_delta') deltas.push(m.event.delta.text)
    if (m.type === '_puppeteer_log') logs.push(m.text)
  }
})

// One prompt line per offset, split in two writes at that byte of PAYLOAD.
const payload = Buffer.from(PAYLOAD)
for (let k = 1; k < payload.length; k++) {
  const bytes = Buffer.from(JSON.stringify({ type: 'prompt', text: PAYLOAD }) + '\n')
  const at = bytes.indexOf(payload) + k
  child.stdin.write(bytes.subarray(0, at))
  await sleep(GAP_MS)
  child.stdin.write(bytes.subarray(at))
  await sleep(GAP_MS)
}

const turnTexts = () => existsSync(rpcOut)
  ? readFileSync(rpcOut, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((r) => r.method === 'turn/start').map((r) => r.text)
  : []
const logged = () => logs.filter((t) => t === PAYLOAD).length
const deadline = Date.now() + 20000
while (Date.now() < deadline && !(turnTexts().length >= offsets && deltas.length >= offsets && logged() >= offsets)) await sleep(100)
try { child.kill() } catch {}

const texts = turnTexts()
const stdoutOk = deltas.length === offsets && deltas.every((t) => t === PAYLOAD)
const stderrOk = logged() === offsets && !logs.some((t) => t.includes('�'))
const stdinOk = texts.length === offsets && texts.every((t) => t === PAYLOAD)
const pass = stdoutOk && stderrOk && stdinOk
console.log(JSON.stringify({ stdoutOk, stderrOk, stdinOk, offsets, pass }))
process.exit(pass ? 0 : 1)
