// PUPPETEER_NO_PERSIST=1 (a side task) makes thread/start ephemeral even when
// tools stay on; a normal run sends no `ephemeral` at all.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

async function threadStartParams(extraEnv) {
  const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-nopersist-'))
  const log = join(work, 'fixture.jsonl')
  const env = { ...process.env, PUPPETEER_CODEX_PATH: fixture, PUPPETEER_FIXTURE_LOG: log }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_NO_PERSIST', 'PUPPETEER_CODEX_NO_TOOLS']) delete env[k]
  await new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], { cwd: work, stdio: ['pipe', 'pipe', 'pipe'], env: { ...env, ...extraEnv } })
    let buffer = ''
    let settled = false
    const finish = () => {
      if (settled) return
      settled = true
      try { child.kill() } catch {}
      resolve()
    }
    child.stdout.on('data', (chunk) => {
      buffer += chunk.toString()
      for (const line of buffer.split('\n')) {
        try {
          const m = JSON.parse(line)
          if (m.type === 'result' || m.type === '_puppeteer_error') setTimeout(finish, 150)
        } catch {}
      }
    })
    child.on('exit', finish)
    child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
    setTimeout(finish, 10_000)
  })
  const entries = readFileSync(log, 'utf8').trim().split('\n').map((l) => JSON.parse(l))
  return entries.find((e) => e.method === 'thread/start').params
}

const persistOnly = await threadStartParams({ PUPPETEER_NO_PERSIST: '1' })
assert.equal(persistOnly.ephemeral, true, 'NO_PERSIST alone must make the thread ephemeral')

const noTools = await threadStartParams({ PUPPETEER_CODEX_NO_TOOLS: '1' })
assert.equal(noTools.ephemeral, true)

const normal = await threadStartParams({})
assert.ok(!('ephemeral' in normal), 'a normal run must not send ephemeral')

console.log('ok   NO_PERSIST makes a side task ephemeral; normal runs untouched')
