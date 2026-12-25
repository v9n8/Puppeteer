#!/usr/bin/env node
// An overloaded turn on a REAL codex app-server, behind the real sidecar: the
// model is the local fake Responses API (test-fixture-responses-api.mjs), whose
// call for the second turn fails as an overloaded OpenAI does. The sidecar
// retries the turn (model-fallback.mjs); this checks that the thread then holds
// the user messages of that turn and of the turn before it once each: the
// retry, the next turn and a later session that resumes the thread each send
// them once to the model.
//
// Codex (PUPPETEER_CODEX_PATH, else `codex` on PATH; none, or Windows →
// `skipped`, exit 0, as on CI) runs with HOME / CODEX_HOME in a throwaway
// folder under the OS temp dir and a fake key. No login, no network: the only
// provider is 127.0.0.1.
//
// Run: node test-overload-real-codex.mjs   (from the sidecar-codex/ dir)

import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { existsSync, realpathSync, statSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { delimiter, dirname, join, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Inconclusive, baseEnv, makeWorld, removeWorld, runCases } from '../sidecar/test-fixtures/real-cli-harness.mjs'
import { startResponsesApi } from './test-fixture-responses-api.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const P0 = 'AF80-PROBE-0', P1 = 'AF80-PROBE-1', P2 = 'AF80-PROBE-2', P3 = 'AF80-PROBE-3'
const PROBES = [P0, P1, P2, P3]
const TURN_MS = 60_000

// `{ bin }` or `{ skip }`, as test-mcp-tool-approvals.mjs finds it. Windows is
// skipped: CI has no codex there, and its `.cmd` shim needs a JS entry.
function findCodex(env = process.env) {
  if (process.platform === 'win32') return { skip: 'the real-Codex cases run on macOS / Linux' }
  if (env.PUPPETEER_CODEX_PATH) return existsSync(env.PUPPETEER_CODEX_PATH) ? { bin: env.PUPPETEER_CODEX_PATH } : { skip: `PUPPETEER_CODEX_PATH ${env.PUPPETEER_CODEX_PATH} not found` }
  const bin = (env.PATH || '').split(delimiter).filter(Boolean).map((d) => join(d, 'codex')).find((f) => existsSync(f))
  return bin ? { bin } : { skip: 'no Codex CLI (set PUPPETEER_CODEX_PATH or put codex on PATH)' }
}

// No codex process may read or write the real ~/.codex, nor get a real key.
function sealedEnv(world) {
  const env = { ...baseEnv(world), CODEX_HOME: world.config, AF80_FAKE_KEY: 'fake' }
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

// One sidecar process on `world`: each prompt is sent once the previous one has
// its `result`. Every wait is bounded; a session that does not finish is
// Inconclusive, never green.
function session(world, env, prompts) {
  const child = spawn(process.execPath, [join(here, 'index.mjs')], { cwd: realpathSync(world.cwd), env, stdio: ['pipe', 'pipe', 'pipe'] })
  const s = { threadId: null, results: [], warns: [], debug: [], errors: [], stderr: '' }
  return new Promise((done, fail) => {
    let buf = '', next = 0, timer = null
    const send = () => {
      clearTimeout(timer)
      if (next >= prompts.length) {
        // stdin EOF ends the sidecar and its codex; a hung one is killed.
        child.stdin.end()
        timer = setTimeout(() => child.kill('SIGKILL'), 10_000)
        return
      }
      timer = setTimeout(() => { child.kill('SIGKILL'); fail(new Inconclusive(`no result for "${prompts[next - 1]}" in ${TURN_MS / 1000} s; stderr: ${s.stderr.slice(-300)}`)) }, TURN_MS)
      child.stdin.write(JSON.stringify({ type: 'prompt', text: prompts[next++] }) + '\n')
    }
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let m
        try { m = JSON.parse(line) } catch { continue }
        if (m.type === 'system' && m.subtype === 'init') s.threadId ??= m.session_id
        else if (m.type === '_puppeteer_ready') send()
        else if (m.type === 'result') { s.results.push(m.subtype); send() }
        else if (m.type === '_puppeteer_error') s.errors.push(String(m.error))
        else if (m.type === '_puppeteer_log' && m.level === 'warn') s.warns.push(m.text)
        else if (m.type === '_puppeteer_log' && m.level === 'debug') s.debug.push(m.text)
      }
    })
    child.stderr.on('data', (d) => { s.stderr = (s.stderr + d).slice(-2000) })
    child.on('exit', (code) => {
      clearTimeout(timer)
      if (s.results.length < prompts.length) fail(new Inconclusive(`the sidecar exited (${code}) after ${s.results.length} of ${prompts.length} results; errors: ${s.errors.join(' | ')}; stderr: ${s.stderr.slice(-300)}`))
      else done(s)
    })
  })
}

const found = findCodex()
if (found.skip) {
  console.log(`skipped: ${found.skip}`)
  process.exit(0)
}

const world = makeWorld('pp-af80-')
const before = realCodexSnapshot()
// A plain turn first: a revert that also dropped the turn before the failed
// one would show as PROBE-0 missing from the later calls.
const api = await startResponsesApi({ needles: PROBES, overloadFirst: 1, overloadAfter: 1 })
let code = 1
try {
  const env = sealedEnv(world)
  const raw = spawnSync(found.bin, ['--version'], { cwd: world.cwd, env, encoding: 'utf8', timeout: 30_000 }).stdout?.trim() || ''
  const version = /(\d+\.\d+\.\d+)/.exec(raw)?.[1] ?? ''
  console.log(`${raw || 'codex (version unknown)'} at ${found.bin}`)
  const toml = (s) => JSON.stringify(s)
  writeFileSync(join(world.config, 'config.toml'), [
    'model_provider = "fake"', 'model = "gpt-fake"',
    `[projects.${toml(realpathSync(world.cwd))}]`, 'trust_level = "trusted"',
    '[model_providers.fake]', 'name = "fake"', `base_url = ${toml(api.baseUrl)}`, 'env_key = "AF80_FAKE_KEY"',
    // Codex's own retries off: the overload reaches the sidecar at once.
    'wire_api = "responses"', 'request_max_retries = 0', 'stream_max_retries = 0', '',
  ].join('\n'))
  const sidecarEnv = (extra = {}) => ({
    ...env,
    PUPPETEER_CODEX_PATH: found.bin,
    PUPPETEER_CODEX_VERSION: version,
    PUPPETEER_CODEX_KEEP_OPEN: '1',
    PUPPETEER_CODEX_OVERLOAD_WAIT_SCALE: '0.01',
    PUPPETEER_PERMISSION_MODE: 'default',
    ...extra,
  })
  const calls = () => api.requests.filter((r) => r.served)
  // The model calls of the turn that sent `needle`: the latest probe they hold.
  const holding = (needle) => calls().filter((r) => [...PROBES].reverse().find((n) => r.counts[n] > 0) === needle)
  // The earlier turns a model call sends: each exactly once.
  const once = (r, what) => {
    for (const n of [P0, P1]) assert.equal(r.counts[n], 1, `${what} sent ${n} ${r.counts[n]} times`)
  }
  let first = null

  code = await runCases({
    async 'an overloaded try of the second turn is retried and the turn succeeds'() {
      first = await session(world, sidecarEnv(), [`${P0} say hi`, `${P1} say hi`, `${P2} say hi`])
      assert.deepEqual(calls().slice(0, 2).map((r) => r.served), ['ok', 'overloaded'], 'the fake did not serve the overload on the second call')
      assert.deepEqual(first.results, ['success', 'success', 'success'])
      assert.ok(first.warns.some((w) => w.startsWith('Codex is overloaded, retrying (1/5)')), `no retry warning: ${first.warns.join(' | ')}`)
      return `warns: ${first.warns.join(' | ')}`
    },
    'the retry and the next turn send the overloaded message and the turn before it once'() {
      if (!first) throw new Inconclusive('session 1 did not run')
      const [failed, retry] = holding(P1)
      const next = holding(P2)
      assert.ok(failed && retry && next.length === 1, `model calls: ${JSON.stringify(calls())}`)
      once(retry, 'the retry')
      once(next[0], 'the next turn')
      return `debug: ${first.debug.filter((t) => /revert|overloaded try/.test(t)).join(' | ') || 'none'}`
    },
    async 'the thread Codex reloads holds each message once'() {
      if (!first?.threadId) throw new Inconclusive('session 1 reported no thread')
      const later = await session(world, sidecarEnv({ PUPPETEER_RESUME_SESSION: first.threadId }), [`${P3} say hi`])
      assert.deepEqual(later.results, ['success'])
      const resumed = holding(P3)
      assert.equal(resumed.length, 1, `model calls: ${JSON.stringify(calls())}`)
      once(resumed[0], 'the resumed thread')
    },
    'only the local fake was asked, the real ~/.codex is unchanged, no temp world is left'() {
      removeWorld(world)
      assert.deepEqual(realCodexSnapshot(), before)
      assert.equal(existsSync(world.root), false)
      assert.equal(calls().length, 5, `model calls: ${JSON.stringify(calls())}`)
      return `fake API paths: ${[...new Set(api.requests.map((r) => r.path))].join(', ')}`
    },
  })
  console.log(`\n| # | served | ${PROBES.join(' | ')} |\n|---|---|---|---|---|---|`)
  calls().forEach((r, i) => console.log(`| ${i + 1} | ${r.served} | ${PROBES.map((n) => r.counts[n]).join(' | ')} |`))
} finally {
  await api.close()
  removeWorld(world)
}
process.exit(code)
