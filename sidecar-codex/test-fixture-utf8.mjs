#!/usr/bin/env node
// App-server fixture for test-utf8-framing.mjs. Records each turn/start's text
// to PUPPETEER_UTF8_RPC_OUT (NDJSON). On the first turn it writes one
// agentMessage delta line on stdout, and one plain line on stderr, per byte
// offset inside PAYLOAD, split in two writes at that offset — so a multi-byte
// UTF-8 char reaches the sidecar in two chunks. Every turn then completes.
import { appendFileSync } from 'node:fs'

// A session reads codex's configured MCP servers first (mcp-guard.mjs): none.
if (process.argv[2] === 'mcp') {
  process.stdout.write('[]\n')
  process.exit(0)
}

// 3-byte CJK, a 4-byte emoji, precomposed and combining Vietnamese.
const PAYLOAD = '日本語テスト 🎉 Tiếng Việt / Vie\u0323\u0302t'
const GAP_MS = 15
const out = process.env.PUPPETEER_UTF8_RPC_OUT
// Every stdout write goes through one queue: no reply may land between the
// two halves of a split line.
let queue = Promise.resolve()
const enqueue = (fn) => { queue = queue.then(fn) }
const send = (m) => enqueue(() => { process.stdout.write(JSON.stringify(m) + '\n') })
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let firstTurn = true

// Write `line` split at every byte offset inside PAYLOAD, one pair per offset.
async function splitWrites(stream, lineAt) {
  const payload = Buffer.from(PAYLOAD)
  for (let k = 1; k < payload.length; k++) {
    const bytes = Buffer.from(lineAt(k))
    const at = bytes.indexOf(payload) + k
    stream.write(bytes.subarray(0, at))
    await sleep(GAP_MS)
    stream.write(bytes.subarray(at))
    await sleep(GAP_MS)
  }
}

function runTurn(m) {
  const turn = { id: `turn-${m.id}` }
  send({ jsonrpc: '2.0', id: m.id, result: { turn } })
  if (firstTurn) {
    firstTurn = false
    enqueue(() => splitWrites(process.stdout, (k) => JSON.stringify({
      jsonrpc: '2.0', method: 'item/agentMessage/delta',
      params: { threadId: m.params.threadId, itemId: `u-${k}`, delta: PAYLOAD },
    }) + '\n'))
    enqueue(() => splitWrites(process.stderr, () => `${PAYLOAD}\n`))
  }
  send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: m.params.threadId, turn } })
}

// Decoded as UTF-8 here, so a corrupt prompt text comes from the sidecar.
process.stdin.setEncoding('utf8')
let buffer = ''
process.stdin.on('data', (chunk) => {
  buffer += chunk
  let nl
  while ((nl = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, nl).trim()
    buffer = buffer.slice(nl + 1)
    if (!line) continue
    let m
    try { m = JSON.parse(line) } catch { continue }
    if (m.method === 'turn/start') {
      appendFileSync(out, JSON.stringify({ method: m.method, text: m.params.input?.[0]?.text }) + '\n')
      runTurn(m)
    } else if (m.id === undefined) {
      continue
    } else if (m.method === 'thread/start') {
      send({ jsonrpc: '2.0', id: m.id, result: { thread: { id: 'fixture-thread' }, model: 'fixture' } })
    } else {
      send({ jsonrpc: '2.0', id: m.id, result: {} })
    }
  }
})
