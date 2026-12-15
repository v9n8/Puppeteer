// Verify before done on Codex, end to end against the fixture app-server: with
// PUPPETEER_VERIFY_ON_STOP=1 a user turn that changed files and ran no check
// gets exactly one more turn/start with VERIFY_REASON on the same thread, and
// still ends with one `result` / `_puppeteer_done` carrying both rounds' usage.
// No round for a check that ran, a declined or failed edit, a failed, stopped
// or over-budget turn, a slash call, a tool-less session or the flag unset; a
// refused round ends the turn as the first round left it.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { VERIFY_REASON } from './verify-patterns.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

const baseEnv = { ...process.env }
for (const k of [
  'PUPPETEER_VERIFY_ON_STOP', 'PUPPETEER_UNWATCHED', 'PUPPETEER_MAX_TURNS', 'PUPPETEER_ADDITIONAL_DIRS',
  'PUPPETEER_CODEX_COMPACT_LIMIT', 'PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION', 'PUPPETEER_ROLLBACK_TURNS',
  'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING',
  'PUPPETEER_CODEX_SEED_STYLE', 'PUPPETEER_CODEX_INSTRUCTIONS', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_CODEX_NO_TOOLS',
  'PUPPETEER_CODEX_VERSION', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_ITEMS', 'PUPPETEER_FIXTURE_SLASH',
  'PUPPETEER_FIXTURE_RPC', 'PUPPETEER_CODEX_SANDBOX', 'PUPPETEER_CODEX_APPROVAL',
]) delete baseEnv[k]

// Every sidecar leads a process group of its own, so a hung run's fixture goes too.
const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

// `script`: the usage-mode script (PUPPETEER_FIXTURE_USAGE), or env carries
// items mode. `prompts` go out once the sidecar is ready; `onReady(send)` and
// `afterMs` let a case send more (an interrupt) later.
function run(name, { script, env = {}, prompts = ['go'], interruptAfterMs } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-verify-${name}-`))
  const log = join(work, 'fixture.log')
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      detached: true,
      env: {
        ...baseEnv,
        CODEX_HOME: work,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        PUPPETEER_FIXTURE_LOG: log,
        ...(script ? { PUPPETEER_FIXTURE_USAGE: JSON.stringify(script) } : {}),
        ...env,
      },
    })
    groups.add(child.pid)
    const out = []
    let buf = ''
    const send = (cmd) => { try { child.stdin.write(JSON.stringify(cmd) + '\n') } catch {} }
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        out.push(msg)
        if (msg.type === '_puppeteer_ready') {
          for (const text of prompts) send({ type: 'prompt', text })
          if (interruptAfterMs) setTimeout(() => send({ type: 'interrupt' }), interruptAfterMs)
        }
      }
    })
    child.stderr.on('data', () => {})
    // A hang fails the case instead of blocking CI.
    const timer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL') } catch {} }, 8000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      const requests = existsSync(log) ? readFileSync(log, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []
      const turnStarts = requests.filter((r) => r.method === 'turn/start')
      const logs = out.filter((m) => m.type === '_puppeteer_log')
      resolve({
        code,
        out,
        results: out.filter((m) => m.type === 'result'),
        dones: out.filter((m) => m.type === '_puppeteer_done'),
        errors: out.filter((m) => m.type === '_puppeteer_error'),
        failed: out.filter((m) => m.type === '_puppeteer_turn_failed'),
        limits: out.filter((m) => m.type === '_puppeteer_limit_reached'),
        infos: logs.filter((m) => m.level === 'info').map((m) => m.text),
        warns: logs.filter((m) => m.level === 'warn').map((m) => m.text),
        turnStarts,
        texts: turnStarts.map((r) => r.params?.input?.[0]?.text),
        interrupts: requests.filter((r) => r.method === 'turn/interrupt'),
        slashCalls: requests.filter((r) => r.method === 'thread/compact/start' || r.method === 'review/start'),
      })
    })
  })
}

const ON = { PUPPETEER_VERIFY_ON_STOP: '1' }
const T = 'fixture-thread'
const file = (status = 'completed') => ({ type: 'fileChange', id: `f-${status}`, changes: [{ path: 'a.txt', kind: 'update', diff: '' }], status })
const cmd = (command, status = 'completed', exitCode = 0) => ({ type: 'commandExecution', id: `c-${command}`, command, status, exitCode, aggregatedOutput: '' })
// One model request's update: `total` the thread's sum after it, `last` the request.
const usage = (totalIn, totalOut, lastIn, lastOut) => ({
  total: { inputTokens: totalIn, cachedInputTokens: 0, outputTokens: totalOut },
  last: { inputTokens: lastIn, cachedInputTokens: 0, outputTokens: lastOut },
})
const isVerifyLine = (t) => /asked it once to run the project's checks/.test(t)
const failures = []
const check = (name, ok, detail) => { if (!ok) failures.push(`${name}: ${JSON.stringify(detail)}`) }

// AC-1, AC-2, AC-15, AC-17: an edit and no check → one verify round, one result
// with both rounds' usage, one info line.
{
  const r = await run('edit-no-check', {
    env: ON,
    script: { turns: [{ items: [file()], updates: [usage(100, 10, 100, 10)] }, { updates: [usage(250, 30, 150, 20)] }] },
  })
  check('AC-1 two turn/start, the 2nd is VERIFY_REASON on the same thread', r.turnStarts.length === 2 && r.texts[1] === VERIFY_REASON &&
    r.turnStarts.every((t) => t.params.threadId === T) && r.turnStarts[1].params.input.length === 1, r.texts)
  check('AC-2 one result and one done, after the verify round', r.results.length === 1 && r.dones.length === 1 &&
    r.out.indexOf(r.results[0]) < r.out.indexOf(r.dones[0]) && r.code === 0, { results: r.results.length, dones: r.dones.length, code: r.code })
  check('AC-15 usage covers both rounds', r.results[0]?.usage?.input_tokens === 250 && r.results[0]?.usage?.output_tokens === 30 &&
    r.results[0]?.subtype === 'success', r.results[0])
  check('AC-17 one info line for the round', r.infos.filter(isVerifyLine).length === 1 && r.warns.length === 0, { infos: r.infos, warns: r.warns })
}

// AC-3: a failed check still ran.
{
  const r = await run('failed-check', { env: ON, script: { turns: [{ items: [file(), cmd('pnpm test', 'failed', 1)] }] } })
  check('AC-3 no round after a red check', r.turnStarts.length === 1 && r.results.length === 1, r.texts)
}

// AC-4: a shell write is an edit.
{
  const r = await run('sed-i', { env: ON, script: { turns: [{ items: [cmd('sed -i s/a/b/ x.txt')] }, {}] } })
  check('AC-4 sed -i asks for a round', r.turnStarts.length === 2 && r.texts[1] === VERIFY_REASON && r.results.length === 1, r.texts)
}

// AC-5: shell-wrapped commands are read as their scripts.
{
  const r = await run('wrapped', { env: ON, script: { turns: [{ items: [cmd("/bin/zsh -lc 'echo x > a.txt'"), cmd("/bin/zsh -lc 'make test'")] }] } })
  check('AC-5 wrapped write + wrapped check → no round', r.turnStarts.length === 1, r.texts)
}

// AC-6: declined or failed edits changed nothing.
{
  const r = await run('declined', { env: ON, script: { turns: [{ items: [file('declined'), file('failed')] }] } })
  check('AC-6 no round for declined / failed edits', r.turnStarts.length === 1, r.texts)
}

// AC-7: the verify round's own edits ask for nothing more.
{
  const r = await run('round-edits', { env: ON, script: { turns: [{ items: [file()] }, { items: [file()] }, { items: [file()] }] } })
  check('AC-7 never a third turn/start', r.turnStarts.length === 2 && r.results.length === 1, r.texts)
}

// AC-8: two prompts, each edits → each gets its own round.
{
  const r = await run('two-prompts', {
    env: ON,
    prompts: ['p1', 'p2'],
    script: { turns: [{ items: [file()] }, { items: [file()] }, { items: [file()] }, { items: [file()] }] },
  })
  check('AC-8 four turn/start in order, two results', JSON.stringify(r.texts) === JSON.stringify(['p1', VERIFY_REASON, 'p2', VERIFY_REASON]) &&
    r.results.length === 2 && r.dones.length === 2, r.texts)
}

// AC-9: flag unset → today's single turn.
{
  const r = await run('flag-unset', { script: { turns: [{ items: [file()] }, {}] } })
  check('AC-9 one turn/start without the flag', r.turnStarts.length === 1 && r.results.length === 1 && r.infos.filter(isVerifyLine).length === 0, r.texts)
}

// AC-10: a failed first round, a stopped one, one stopped by the request limit.
{
  const failed = await run('turn-failed', { env: ON, script: { turns: [{ items: [file()], status: 'failed', error: { message: 'boom' } }, {}] } })
  check('AC-10 failed → no round', failed.turnStarts.length === 1 && failed.results[0]?.subtype === 'error_during_execution', failed.texts)
  const paced = { everyMs: 15, maxUpdates: 40, items: [file()], updates: [usage(100, 10, 100, 10)] }
  const stopped = await run('turn-stopped', { env: ON, script: { turns: [paced, {}] }, interruptAfterMs: 150 })
  check('AC-10 Stop → no round', stopped.turnStarts.length === 1 && stopped.results[0]?.subtype === 'interrupted', { texts: stopped.texts, results: stopped.results })
  const steps = Array.from({ length: 12 }, (_, i) => usage(100 * (i + 1), 10 * (i + 1), 100, 10))
  const limited = await run('turn-limit', { env: { ...ON, PUPPETEER_MAX_TURNS: '2' }, script: { turns: [{ ...paced, updates: steps }, {}] } })
  check('AC-10 request limit → no round', limited.turnStarts.length === 1 && limited.results[0]?.subtype === 'error_max_turns', { texts: limited.texts, results: limited.results })
}

// AC-11: slash calls never get a round, even when their turn edited.
{
  const edit = [{ method: 'item/completed', params: { threadId: T, turnId: 'fixture-turn', item: file() } }]
  const r = await run('slash', {
    env: {
      ...ON,
      PUPPETEER_FIXTURE_ITEMS: '[]',
      PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': edit, 'review/start': edit }),
    },
    prompts: ['/compact', '/review'],
  })
  check('AC-11 no turn/start for /compact and /review', r.turnStarts.length === 0 && r.slashCalls.length === 2 && r.results.length === 2, { texts: r.texts, slash: r.slashCalls.length, results: r.results.length })
}

// AC-12: a tool-less session never gets a round.
{
  const r = await run('no-tools', { env: { ...ON, PUPPETEER_CODEX_NO_TOOLS: '1' }, script: { turns: [{ items: [file()] }, {}] } })
  check('AC-12 tool-less → no round', r.turnStarts.length === 1 && r.results.length === 1, r.texts)
}

// AC-13: a prompt written during the first round starts after the verify round,
// and the first result counts rounds 1 and 2 only.
{
  const r = await run('queued', {
    env: ON,
    prompts: ['p1', 'p2'],
    script: { turns: [{ items: [file()], updates: [usage(100, 10, 100, 10)] }, { updates: [usage(250, 30, 150, 20)] }, { updates: [usage(1250, 130, 1000, 100)] }] },
  })
  check('AC-13 order p1, verify, p2; first result is rounds 1+2', JSON.stringify(r.texts) === JSON.stringify(['p1', VERIFY_REASON, 'p2']) &&
    r.results.length === 2 && r.results[0].usage?.input_tokens === 250 && r.results[1].usage?.input_tokens === 1000, { texts: r.texts, results: r.results.map((x) => x.usage) })
}

// AC-14: the budget runs on across both rounds.
{
  const r = await run('budget', {
    env: { ...ON, PUPPETEER_MAX_TURNS: '3' },
    script: { turns: [
      { items: [file()], updates: [usage(100, 10, 100, 10), usage(200, 20, 100, 10)] },
      { everyMs: 15, maxUpdates: 12, updates: Array.from({ length: 12 }, (_, i) => usage(300 + 100 * i, 30 + 10 * i, 100, 10)) },
    ] },
  })
  check('AC-14 the verify round is stopped at the shared limit', r.turnStarts.length === 2 && r.interrupts.length === 1 &&
    r.interrupts[0].params?.turnId === 'turn-1' && r.results.length === 1 && r.results[0].subtype === 'error_max_turns' &&
    r.limits.length === 1, { texts: r.texts, interrupts: r.interrupts.length, results: r.results })
}

// AC-16: a refused verify round ends the turn as the first round left it.
{
  const r = await run('refused', { env: ON, script: { turns: [{ items: [file()], updates: [usage(100, 10, 100, 10)] }, { fail: true }] } })
  check('AC-16 refused round → first round success, a warning, no failure', r.turnStarts.length === 2 && r.results.length === 1 &&
    r.results[0].subtype === 'success' && r.results[0].usage?.input_tokens === 100 && r.dones.length === 1 &&
    r.warns.length === 1 && r.errors.length === 0 && r.failed.length === 0 && r.code === 0, { results: r.results, warns: r.warns, errors: r.errors, failed: r.failed.length })
}

// A refused verify round whose held completion already ended the turn: the
// warning still goes out, and no second result. Codex 0.154 lists background
// terminals, which delays that result past the refusal.
for (const version of [null, '0.154.0']) {
  const held = [{ method: 'turn/started', params: { threadId: T, turn: { id: 'turn-1' } } },
    { method: 'turn/completed', params: { threadId: T, turn: { id: 'old', status: 'completed' } } }]
  const r = await run(`refused-held-${version ?? 'default'}`, { env: { ...ON, ...(version && { PUPPETEER_CODEX_VERSION: version }) },
    script: { turns: [{ items: [file()], updates: [usage(100, 10, 100, 10)] }, { fail: true, before: held }] } })
  check(`refused round after a held completion (codex ${version ?? 'default'}) → one result, a warning, no failure`, r.results.length === 1 &&
    r.results[0].subtype === 'success' && r.dones.length === 1 && r.warns.filter((w) => /Could not ask Codex/.test(w)).length === 1 &&
    r.errors.length === 0 && r.failed.length === 0 && r.code === 0, { results: r.results.length, warns: r.warns, errors: r.errors, failed: r.failed.length })
}

// Codex 0.154: the turn's result waits for the background-terminal list. A
// Stop in that wait finds no turn to interrupt; it still means no verify round.
{
  const r = await run('stop-in-list-wait', { env: { ...ON, PUPPETEER_CODEX_VERSION: '0.154.0', PUPPETEER_FIXTURE_LIST_MS: '400' },
    interruptAfterMs: 150, script: { turns: [{ items: [file()], updates: [usage(100, 10, 100, 10)] }, {}] } })
  check('Stop while the result waits for the list → no round, the turn ends stopped', r.turnStarts.length === 1 &&
    r.results.length === 1 && r.results[0].subtype === 'interrupted' && !r.infos.some(isVerifyLine) && r.dones.length === 1 &&
    r.errors.length === 0 && r.interrupts.length === 0 && r.code === 0, { texts: r.texts, results: r.results, infos: r.infos })
}

console.log(JSON.stringify({ failures, pass: failures.length === 0 }))
process.exit(failures.length ? 1 : 0)
