// Fork on Codex (UX-28): a resume with PUPPETEER_FORK_SESSION=1 copies the
// thread (thread/fork, never thread/resume) and goes on in the copy, rolled
// back to the turns the fork keeps — before system.init, which names the new
// thread, and before any turn. A server that hands back the source thread
// stops the run: the source is never continued in place. Against a fixture
// like codex-cli 0.133 (thread/rollback) and one like openai/codex@d15bf1d
// (thread/revert only, PUPPETEER_FIXTURE_CODEX=head). A refused thread/fork (the
// source still runs a turn, TU-09 side chat) stops before system.init, so the
// pending fork record stays and the next resume tries again. A fork at a turn
// whose copy lists no turns cannot be cut: it goes on whole, with a warning.
import { spawn } from 'node:child_process'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-framing.mjs')

function runSidecar(name, env) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-fork-${name}-`))
  const rpcOut = join(work, 'rpc.ndjson')
  // None of the caller's PUPPETEER_* / GIT_CONFIG_*: a shell inside a Puppeteer session carries
  // the session's own (resume id, extra folders…).
  const childEnv = { ...process.env }
  for (const k of Object.keys(childEnv)) if (/^PUPPETEER_|^GIT_CONFIG_(COUNT|PARAMETERS|KEY_\d+|VALUE_\d+)$/.test(k)) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: { ...childEnv, PUPPETEER_PERMISSION_MODE: 'default', PUPPETEER_CODEX_PATH: fixture, PUPPETEER_FRAMING_RPC_OUT: rpcOut, ...env },
    })
    let init = null
    const titles = []
    const errors = []
    const warns = []
    let buf = ''
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        try {
          const m = JSON.parse(line)
          if (m.type === 'system' && m.subtype === 'init' && !init) init = m
          if (m.type === '_puppeteer_thread_title') titles.push([init?.session_id, m.threadId, m.title])
          if (m.type === '_puppeteer_error') errors.push(String(m.error))
          if (m.type === '_puppeteer_log' && m.level === 'warn') warns.push(String(m.text))
        } catch {}
      }
    })
    child.stdin.write(JSON.stringify({ type: 'prompt', text: 'again' }) + '\n')
    setTimeout(() => {
      try { child.kill() } catch {}
      const rpc = existsSync(rpcOut)
        ? readFileSync(rpcOut, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l))
        : []
      resolve({ methods: rpc.map((r) => r.method).filter((m) => m !== 'config/read'), rpc, init, titles, errors, warns })
    }, 1500)
  })
}

// Keep 2 of the 5 turns the copy holds: roll the copy back 3, then go on in it.
const a = await runSidecar('keep', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '2', PUPPETEER_FIXTURE_TURNS: '5', PUPPETEER_FIXTURE_THREAD_TITLE: 'Fork title' })
const rollback = a.rpc.find((r) => r.method === 'thread/rollback')
const turn = a.rpc.find((r) => r.method === 'turn/start')
const keepOk = a.methods.join(',') === 'thread/fork,thread/rollback,turn/start' &&
  a.rpc[0].params.threadId === 'thr-src' &&
  rollback.params.threadId === 'fork-of-thr-src' && rollback.params.numTurns === 3 &&
  turn.params.threadId === 'fork-of-thr-src' && a.init?.session_id === 'fork-of-thr-src'

// The whole thread kept: nothing to roll back.
const b = await runSidecar('whole', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '5', PUPPETEER_FIXTURE_TURNS: '5' })
const wholeOk = b.methods.join(',') === 'thread/fork,turn/start' && b.init?.session_id === 'fork-of-thr-src'

// A server that does not copy the thread: no turn runs, no init.
const c = await runSidecar('same-id', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '1', PUPPETEER_FIXTURE_TURNS: '3', PUPPETEER_FIXTURE_FORK_SAME_ID: '1' })
const refusedOk = c.methods.join(',') === 'thread/fork' && c.init === null

// Without a thread to resume there is nothing to fork; a plain resume does not fork.
const d = await runSidecar('no-resume', { PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '1', PUPPETEER_FIXTURE_THREAD_TITLE: 'Stale title', PUPPETEER_FIXTURE_THREAD_TITLE_UPDATE: 'Updated title' })
const freshOk = d.methods.join(',') === 'thread/start,turn/start'
const e = await runSidecar('plain', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_KEEP_TURNS: '1', PUPPETEER_FIXTURE_TURNS: '3', PUPPETEER_FIXTURE_THREAD_TITLE: 'Resumed title', PUPPETEER_FIXTURE_THREAD_TITLE_UPDATE: 'Live title' })
const plainOk = e.methods.join(',') === 'thread/resume,turn/start'

// HEAD: the copy is reverted before its first dropped turn (the 3rd), then goes on.
const h = await runSidecar('head', { PUPPETEER_FIXTURE_CODEX: 'head', PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '2', PUPPETEER_FIXTURE_TURNS: '5' })
const revert = h.rpc.find((r) => r.method === 'thread/revert')
const headOk = h.methods.join(',') === 'thread/fork,thread/revert,turn/start' &&
  revert.params.threadId === 'fork-of-thr-src' && revert.params.beforeTurnId === 't2' &&
  h.rpc.find((r) => r.method === 'turn/start').params.threadId === 'fork-of-thr-src' && h.init?.session_id === 'fork-of-thr-src'
const hw = await runSidecar('head-whole', { PUPPETEER_FIXTURE_CODEX: 'head', PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '5', PUPPETEER_FIXTURE_TURNS: '5' })
const headWholeOk = hw.methods.join(',') === 'thread/fork,turn/start'

// A refused thread/fork: no init, no resume of the source in its place, no turn; the run says why.
const busy = await runSidecar('busy', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1', PUPPETEER_FORK_KEEP_TURNS: '2', PUPPETEER_FIXTURE_TURNS: '3', PUPPETEER_FIXTURE_FORK_BUSY: '1' })
const busyOk = busy.methods.join(',') === 'thread/fork' && busy.init === null &&
  busy.errors.some((e) => e.includes('thread/fork failed: thread has an active turn'))

// A fork at a turn whose copy lists no turns (none, or an empty list): no cut,
// the run goes on in the whole copy and says so once.
// Exactly that many warn lines, and each one is this warning.
const onlyUnlistedWarns = (r, warns) => r.warns.length === warns &&
  r.warns.every((w) => w.includes("did not list the forked thread's turns"))
const wholeFork = (r, warns) => r.methods.join(',') === 'thread/fork,turn/start' &&
  r.init?.session_id === 'fork-of-thr-src' && onlyUnlistedWarns(r, warns)
const fork = { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_FORK_SESSION: '1' }
const unlistedOk = wholeFork(await runSidecar('unlisted', { ...fork, PUPPETEER_FORK_KEEP_TURNS: '2' }), 1)
const emptyOk = wholeFork(await runSidecar('empty', { ...fork, PUPPETEER_FORK_KEEP_TURNS: '2', PUPPETEER_FIXTURE_TURNS: '0' }), 1)
// A cut refused after thread/fork made the copy: no init, no turn, and the
// error names the copy left in Codex. A plain resume's refused cut does not.
const cut = await runSidecar('cut', { ...fork, PUPPETEER_FORK_KEEP_TURNS: '2', PUPPETEER_FIXTURE_TURNS: '5', PUPPETEER_FIXTURE_CUT_ERROR: 'rollback refused' })
const cutOk = cut.methods.join(',') === 'thread/fork,thread/rollback' && cut.init === null &&
  cut.errors.some((e) => e.includes('thread/rollback failed: rollback refused') && e.includes('the forked Codex thread `fork-of-thr-src` was left in Codex'))
const cutPlain = await runSidecar('cut-plain', { PUPPETEER_RESUME_SESSION: 'thr-src', PUPPETEER_ROLLBACK_TURNS: '1', PUPPETEER_FIXTURE_TURNS: '3', PUPPETEER_FIXTURE_CUT_ERROR: 'rollback refused' })
const cutPlainOk = cutPlain.methods.join(',') === 'thread/resume,thread/rollback' && cutPlain.init === null &&
  cutPlain.errors.some((e) => e.includes('thread/rollback failed: rollback refused')) && !cutPlain.errors.some((e) => e.includes('forked Codex thread'))
// Keeping 0 turns, or more than the copy lists, needs no cut: no warning.
const keep0Ok = wholeFork(await runSidecar('keep0-empty', { ...fork, PUPPETEER_FORK_KEEP_TURNS: '0', PUPPETEER_FIXTURE_TURNS: '0' }), 0) &&
  wholeFork(await runSidecar('keep0-unlisted', { ...fork, PUPPETEER_FORK_KEEP_TURNS: '0' }), 0)
const overOk = wholeFork(await runSidecar('over', { ...fork, PUPPETEER_FORK_KEEP_TURNS: '7', PUPPETEER_FIXTURE_TURNS: '5' }), 0) &&
  a.warns.length === 0

assert.deepEqual(a.titles, [['fork-of-thr-src', 'fork-of-thr-src', 'Fork title']])
assert.deepEqual(b.titles, [])
assert.deepEqual(c.titles, [])
assert.deepEqual(d.titles, [['fixture-thread', 'fixture-thread', 'Updated title'], ['fixture-thread', 'fixture-thread', 'Updated title']])
assert.deepEqual(e.titles, [['thr-src', 'thr-src', 'Resumed title'], ['thr-src', 'thr-src', 'Live title']])

const pass = !!(keepOk && wholeOk && refusedOk && freshOk && plainOk && headOk && headWholeOk && busyOk && unlistedOk && emptyOk && keep0Ok && overOk && cutOk && cutPlainOk)
console.log(JSON.stringify({ keepOk, wholeOk, refusedOk, freshOk, plainOk, headOk, headWholeOk, busyOk, unlistedOk, emptyOk, keep0Ok, overOk, cutOk, cutPlainOk, methods: [a.methods, b.methods, c.methods, d.methods, e.methods, h.methods, busy.methods], pass }))
process.exit(pass ? 0 : 1)
