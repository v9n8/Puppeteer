// The run's extra folders (PUPPETEER_ADDITIONAL_DIRS, the broker's JSON array of
// absolute paths) reach a workspace-write Codex sandbox as writable roots: the
// sidecar reads the user's effective roots with config/read and sends both in
// the thread `config` of thread/start, thread/resume and thread/fork (an
// override replaces the user's list), or in turn/start's sandboxPolicy when the
// policy goes on every turn. Read-only, full access, tool-less, or the variable
// unset or invalid: no config/read, and every request is as before.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { additionalDirectoriesFrom } from './codex-config.mjs'
import { additionalDirectoriesFrom as claudeDirs } from '../sidecar/run-dirs.mjs'

const here = dirname(fileURLToPath(import.meta.url))

const baseEnv = { ...process.env }
for (const k of [
  'PUPPETEER_VERIFY_ON_STOP', 'PUPPETEER_UNWATCHED', 'PUPPETEER_MAX_TURNS', 'PUPPETEER_ADDITIONAL_DIRS',
  'PUPPETEER_CODEX_COMPACT_LIMIT', 'PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION', 'PUPPETEER_FORK_KEEP_TURNS',
  'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_APPROVAL', 'PUPPETEER_CODEX_SANDBOX', 'PUPPETEER_CODEX_VERSION',
  'PUPPETEER_CODEX_MCP', 'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_FIXTURE_REFUSE_POLICY',
  'PUPPETEER_FIXTURE_TURNS', 'PUPPETEER_FIXTURE_CONFIG', 'PUPPETEER_FIXTURE_CONFIG_FAIL', 'PUPPETEER_FIXTURE_CONFIG_SILENT',
  'PUPPETEER_CODEX_RPC_TIMEOUT_SCALE', 'PUPPETEER_FIXTURE_USAGE',
  'PUPPETEER_FIXTURE_ITEMS', 'PUPPETEER_FIXTURE_RPC', 'PUPPETEER_CODEX_IMPORT_SESSION',
]) delete baseEnv[k]

const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

function spawnSidecar(work, env) {
  const child = spawn('node', [join(here, 'index.mjs')], {
    cwd: work,
    stdio: ['pipe', 'pipe', 'pipe'],
    detached: true,
    env: { ...baseEnv, CODEX_HOME: work, PUPPETEER_PERMISSION_MODE: 'default', ...env },
  })
  groups.add(child.pid)
  child.stderr.on('data', () => {})
  return child
}

const readLines = (file) => (existsSync(file) ? readFileSync(file, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : [])

// Framing fixture: records the thread calls, config/read and turn/start.
function run(name, env, prompts = ['one']) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-roots-${name}-`))
  const rpcOut = join(work, 'rpc.ndjson')
  const child = spawnSidecar(work, {
    PUPPETEER_CODEX_PATH: join(here, 'test-fixture-framing.mjs'),
    PUPPETEER_FRAMING_RPC_OUT: rpcOut,
    PUPPETEER_FIXTURE_COMPLETE_MS: '100',
    ...env,
  })
  const logs = []
  let buf = ''
  child.stdout.on('data', (d) => {
    buf += d
    let nl
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
      try {
        const m = JSON.parse(line)
        if (m.type === '_puppeteer_log') logs.push(m)
      } catch {}
    }
  })
  for (const text of prompts) child.stdin.write(JSON.stringify({ type: 'prompt', text }) + '\n')
  return new Promise((resolve) => {
    setTimeout(() => {
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      const rpc = readLines(rpcOut)
      // The roots are read before the thread call; the read after it is the reasoning-summary lookup.
      const threadAt = rpc.findIndex((r) => /^thread\/(start|resume|fork)$/.test(r.method))
      const of = (method) => rpc.filter((r, i) => r.method === method && (method !== 'config/read' || threadAt < 0 || i < threadAt)).map((r) => r.params)
      resolve({ of, logs, warns: logs.filter((l) => l.level === 'warn' && !/reasoning summaries/.test(l.text)).map((l) => l.text) })
    }, 1500)
  })
}

// App-server fixture: its log holds the argv and every request (AC-29).
function runFull(name, env) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-roots-full-${name}-`))
  const log = join(work, 'fixture.log')
  const child = spawnSidecar(work, {
    PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
    PUPPETEER_FIXTURE_LOG: log,
    PUPPETEER_FIXTURE_USAGE: JSON.stringify({ turns: [{}] }),
    ...env,
  })
  let buf = ''
  child.stdout.on('data', (d) => {
    buf += d
    if (buf.includes('"_puppeteer_ready"')) { buf = ''; child.stdin.write(JSON.stringify({ type: 'prompt', text: 'one' }) + '\n') }
  })
  return new Promise((resolve) => {
    const timer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL') } catch {} }, 8000)
    child.on('exit', () => {
      clearTimeout(timer)
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      // The temp folder differs per run; nothing else may. Match it JSON-escaped:
      // a Windows path's backslashes are doubled inside the stringified line.
      resolve(readLines(log).map((l) => JSON.stringify(l).split(JSON.stringify(work).slice(1, -1)).join('<work>')))
    })
  })
}

const failures = []
const check = (name, ok, detail) => { if (!ok) failures.push(`${name}: ${JSON.stringify(detail)}`) }
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
const rootsOf = (p) => p?.config?.sandbox_workspace_write?.writable_roots
const RUN = JSON.stringify(['/abs/run'])
const USER = JSON.stringify({ sandbox_workspace_write: { writable_roots: ['/abs/user'], network_access: true } })

// AC-26: no user roots → exactly the run's folder.
{
  const r = await run('fresh', { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG: '{}' })
  const [start] = r.of('thread/start')
  const reads = r.of('config/read')
  check('AC-26 one config/read with the cwd', reads.length === 1 && typeof reads[0]?.cwd === 'string' && reads[0].cwd === start?.cwd, reads)
  check('AC-26 thread/start roots = the run folder', same(rootsOf(start), ['/abs/run']) && start?.sandbox === 'workspace-write', start)
  check('AC-26 turns leave the sandbox alone', r.of('turn/start').length === 1 && r.of('turn/start').every((p) => !('sandboxPolicy' in p)), r.of('turn/start'))
}

// AC-27: the user's roots are kept on start, resume and fork.
for (const [name, env, method] of [
  ['user-start', {}, 'thread/start'],
  ['user-resume', { PUPPETEER_RESUME_SESSION: 'thr-old' }, 'thread/resume'],
  ['user-fork', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1' }, 'thread/fork'],
]) {
  const r = await run(name, { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG: USER, ...env })
  const [params] = r.of(method)
  check(`AC-27 ${method} carries the user's and the run's roots`, same(rootsOf(params), ['/abs/user', '/abs/run']) && r.of('config/read').length === 1, params)
}
{ // A folder the user already has is sent once.
  const r = await run('dedupe', { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG: JSON.stringify({ sandbox_workspace_write: { writable_roots: ['/abs/run'] } }) })
  check('roots without duplicates', same(rootsOf(r.of('thread/start')[0]), ['/abs/run']), r.of('thread/start')[0])
}

// AC-28: read-only and full access get none.
for (const mode of ['plan', 'bypassPermissions']) {
  const r = await run(`mode-${mode}`, { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG: USER, PUPPETEER_PERMISSION_MODE: mode })
  const [start] = r.of('thread/start')
  check(`AC-28 ${mode}: no config/read, no config`, start && r.of('config/read').length === 0 && !('config' in start), start)
}

// AC-29: unset, not JSON, a relative path → the argv and every request as without the variable.
{
  const unset = await runFull('unset', {})
  check('AC-29 baseline ran', unset.length > 3 && unset.some((l) => l.includes('"turn/start"')), unset.length)
  const threadAt = unset.findIndex((l) => /"thread\/(start|resume|fork)"/.test(l))
  check('AC-29 baseline asks no roots config/read', !unset.slice(0, threadAt).some((l) => l.includes('config/read')), '')
  for (const [name, value] of [['not-json', 'not json'], ['relative', '["relative"]'], ['empty', '']]) {
    const lines = await runFull(name, { PUPPETEER_ADDITIONAL_DIRS: value })
    check(`AC-29 ${name}: same argv and requests`, same(lines, unset), { lines, unset })
  }
}

// AC-30: the policy on every turn carries the roots.
{
  const r = await run('refused', { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG: USER, PUPPETEER_RESUME_SESSION: 'thr-old', PUPPETEER_FIXTURE_REFUSE_POLICY: '1' })
  const turns = r.of('turn/start')
  check('AC-30 turn/start sandboxPolicy holds the roots', turns.length === 1 &&
    same(turns[0].sandboxPolicy, { type: 'workspaceWrite', writableRoots: ['/abs/user', '/abs/run'] }), turns)
  const resumes = r.of('thread/resume')
  check('AC-30 the refused-policy retry stays bare', resumes.length === 2 && same(Object.keys(resumes[1]), ['threadId']), resumes)
}

// AC-31: a tool-less session gets none.
{
  const r = await run('no-tools', { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG: USER, PUPPETEER_CODEX_NO_TOOLS: '1' })
  const [start] = r.of('thread/start')
  check('AC-31 tool-less: no config/read, no config', start && r.of('config/read').length === 0 && !('config' in start), start)
}

// config/read failing: no extra roots (never the run's alone), a warning, the session runs.
{
  const r = await run('config-fail', { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG_FAIL: '1' })
  const [start] = r.of('thread/start')
  check('config/read failed → no config, a warning, a turn', start && !('config' in start) && r.warns.length === 1 &&
    /config\/read failed/.test(r.warns[0]) && r.of('turn/start').length === 1, { start, warns: r.warns })
}

// config/read never answering: it gives up after its own 10 s (here scaled to
// 0.1 s; the 60 s default would read 0.6 s), with the same warning and no config.
{
  const r = await run('config-silent', { PUPPETEER_ADDITIONAL_DIRS: RUN, PUPPETEER_FIXTURE_CONFIG_SILENT: '1', PUPPETEER_CODEX_RPC_TIMEOUT_SCALE: '0.01' })
  const [start] = r.of('thread/start')
  check('config/read timed out after 10 s (scaled) → no config, a warning, a turn', start && !('config' in start) &&
    r.warns.length === 1 && /config\/read timed out after 0\.1s/.test(r.warns[0]) && r.of('turn/start').length === 1, { start, warns: r.warns })
}

// The folder rule is the Claude sidecar's.
for (const raw of [undefined, '', 'not json', '["relative"]', '{"a":1}', '["/a","/b"]', '[1]', '"/a"']) {
  const env = raw === undefined ? {} : { PUPPETEER_ADDITIONAL_DIRS: raw }
  const err = console.error
  console.error = () => {}
  const mine = additionalDirectoriesFrom(env)
  const theirs = claudeDirs(env)
  console.error = err
  check(`additionalDirectoriesFrom(${raw}) as on Claude`, same(mine, theirs), { mine, theirs })
}

console.log(JSON.stringify({ failures, pass: failures.length === 0 }))
process.exit(failures.length ? 1 : 0)
