// Codex plan review and mid-session mode switch (AU-37), on the framing
// fixture, which records every turn/start and config/read:
//   - a Plan turn runs codex's plan collaboration mode; one ending with a
//     `plan` item raises an `ExitPlanMode` prompt just before its `result`;
//   - Approve starts one turn in Manual (approval `untrusted`, a workspace-write
//     sandbox read from config.toml, extra folders kept), shown as an injected
//     row; Keep planning starts nothing; a message, steer-less interrupt, abort
//     or closed input withdraws the prompt, and a late answer starts nothing;
//   - a `prompt` line's `mode` switches the next turn (never the one in
//     flight); a refused switch keeps the mode in force and says so;
//   - no prompt in a tool-less session or one that does not stay open.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { IMPLEMENT_TEXT } from './plan-approval.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const PLAN = '# Plan\n1. Add the test\n2. Fix the bug'

const baseEnv = { ...process.env }
for (const k of Object.keys(baseEnv)) if (k.startsWith('PUPPETEER_')) delete baseEnv[k]

const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// One sidecar on the framing fixture: Plan mode, a session that stays open,
// turns that complete after 50 ms with a plan item. `steps` drives it.
async function session(name, env, steps) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-plan-${name}-`))
  const rpcOut = join(work, 'rpc.ndjson')
  const child = spawn('node', [join(here, 'index.mjs')], {
    cwd: work,
    detached: true,
    stdio: ['pipe', 'pipe', 'pipe'],
    env: {
      ...baseEnv,
      PUPPETEER_PERMISSION_MODE: 'plan',
      PUPPETEER_CODEX_PATH: join(here, 'test-fixture-framing.mjs'),
      PUPPETEER_FRAMING_RPC_OUT: rpcOut,
      PUPPETEER_FIXTURE_COMPLETE_MS: '50',
      PUPPETEER_FIXTURE_PLAN_TEXT: PLAN,
      PUPPETEER_CODEX_KEEP_OPEN: '1',
      ...env,
    },
  })
  groups.add(child.pid)
  const msgs = []
  let buf = ''
  child.stdout.on('data', (d) => {
    buf += d
    let nl
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
      try { msgs.push(JSON.parse(line)) } catch {}
    }
  })
  const exited = new Promise((r) => child.on('exit', r))
  const send = (cmd) => child.stdin.write(JSON.stringify(cmd) + '\n')
  // Resolves with the n-th message matching `pred`.
  const waitFor = (pred, n = 1, ms = 4000) => new Promise((resolve, reject) => {
    const t0 = Date.now()
    const tick = () => {
      const hits = msgs.filter(pred)
      if (hits.length >= n) return resolve(hits[n - 1])
      if (Date.now() - t0 > ms) return reject(new Error(`${name}: timed out waiting (${JSON.stringify(msgs.map((m) => m.type))})`))
      setTimeout(tick, 10)
    }
    tick()
  })
  const rpc = () => existsSync(rpcOut)
    ? readFileSync(rpcOut, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l))
    : []
  const turnStarts = () => rpc().filter((r) => r.method === 'turn/start').map((r) => r.params)
  try {
    await waitFor((m) => m.type === '_puppeteer_ready')
    await steps({ send, waitFor, msgs, end: () => child.stdin.end(), exited, turnStarts })
  } finally {
    child.stdin.end()
    await Promise.race([exited, sleep(2000)])
    try { process.kill(-child.pid, 'SIGKILL') } catch {}
  }
  return { msgs, turns: turnStarts(), of: (type) => msgs.filter((m) => m.type === type) }
}

const isType = (type) => (m) => m.type === type
const prompt = (text, mode) => ({ type: 'prompt', text, ...(mode ? { mode } : {}) })
const textOf = (p) => p.input?.[0]?.text
const noPolicy = (p) => !('approvalPolicy' in p) && !('sandboxPolicy' in p)
const collabPlan = (p) => p.collaborationMode?.mode === 'plan' &&
  p.collaborationMode.settings.model === 'fixture' && p.collaborationMode.settings.developer_instructions === null
// A workspace-write object without the user's network setting resets it.
const bareObject = (p) => p.sandboxPolicy?.type === 'workspaceWrite' && !('networkAccess' in p.sandboxPolicy)

const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.stack || e.message}`) }
}

// AC-1, AC-2, AC-6: a plan, its review, Approve.
await check('approve', async () => {
  const r = await session('approve', {
    PUPPETEER_ADDITIONAL_DIRS: JSON.stringify(['/extra']),
    PUPPETEER_FIXTURE_CONFIG: JSON.stringify({ sandbox_workspace_write: { writable_roots: ['/u'], network_access: true } }),
  }, async ({ send, waitFor }) => {
    send(prompt('plan it', 'plan'))
    const req = await waitFor(isType('_puppeteer_permission_request'))
    await waitFor(isType('result'))
    send({ type: 'permission_response', requestId: req.requestId, decision: 'allow', origin: 'local' })
    await waitFor(isType('result'), 2)
    send(prompt('more', 'default'))
    await waitFor(isType('result'), 3)
    send(prompt('and more'))
    await waitFor(isType('result'), 4)
  })
  const reqs = r.of('_puppeteer_permission_request')
  assert.equal(reqs.length, 1, 'one plan review')
  assert.equal(reqs[0].tool_name, 'ExitPlanMode')
  assert.deepEqual(reqs[0].tool_input, { plan: PLAN })
  assert.ok(r.msgs.indexOf(reqs[0]) < r.msgs.findIndex(isType('result')), 'the prompt precedes its turn\'s result')
  assert.ok(r.msgs.some((m) => m.type === 'assistant' && m.message.content[0]?.name === 'ExitPlanMode'), 'the plan card stays')
  const [planTurn, implement, next, later] = r.turns
  assert.ok(collabPlan(planTurn) && noPolicy(planTurn), JSON.stringify(planTurn))
  assert.equal(implement.approvalPolicy, 'untrusted')
  assert.deepEqual(implement.sandboxPolicy, { type: 'workspaceWrite', writableRoots: ['/u', '/extra'], networkAccess: true, excludeTmpdirEnvVar: false, excludeSlashTmp: false })
  assert.equal(implement.collaborationMode?.mode, 'default')
  assert.equal(implement.collaborationMode.settings.developer_instructions, null)
  assert.equal(textOf(implement), IMPLEMENT_TEXT)
  for (const p of [next, later]) assert.ok(noPolicy(p) && !p.collaborationMode, JSON.stringify(p))
  assert.ok(!r.turns.some(bareObject), 'never a bare sandbox object')
  assert.deepEqual(r.of('_puppeteer_mode_changed').map((m) => m.mode), ['default'])
  const synthetic = r.msgs.filter((m) => m.type === 'user' && m.isSynthetic)
  assert.equal(synthetic.length, 1)
  assert.equal(synthetic[0].message.content, IMPLEMENT_TEXT)
  assert.ok(r.msgs.indexOf(synthetic[0]) > r.msgs.indexOf(r.of('result')[0]), 'injected after the plan turn')
})

// AC-3: Keep planning starts nothing and changes nothing.
await check('keep planning', async () => {
  const r = await session('deny', {}, async ({ send, waitFor, turnStarts }) => {
    send(prompt('plan it', 'plan'))
    const req = await waitFor(isType('_puppeteer_permission_request'))
    send({ type: 'permission_response', requestId: req.requestId, decision: 'deny', origin: 'local' })
    await sleep(300)
    assert.equal(turnStarts().length, 1, 'no turn after Keep planning')
    send(prompt('again', 'plan'))
    await waitFor(isType('result'), 2)
  })
  assert.equal(r.turns.length, 2)
  assert.ok(collabPlan(r.turns[1]) && noPolicy(r.turns[1]), JSON.stringify(r.turns[1]))
  assert.equal(r.of('_puppeteer_mode_changed').length, 0)
  assert.ok(!r.msgs.some((m) => m.type === 'user' && m.isSynthetic))
})

// AC-4: a new message withdraws the prompt and runs in Plan; a late answer is ignored.
await check('withdraw on a message', async () => {
  const r = await session('withdraw', {}, async ({ send, waitFor }) => {
    send(prompt('plan it', 'plan'))
    const req = await waitFor(isType('_puppeteer_permission_request'))
    send(prompt('rather this', 'plan'))
    const gone = await waitFor(isType('_puppeteer_permission_cancelled'))
    assert.equal(gone.requestId, req.requestId)
    await waitFor(isType('result'), 2)
    send({ type: 'permission_response', requestId: req.requestId, decision: 'allow', origin: 'local' })
    await sleep(300)
  })
  assert.equal(r.turns.length, 2, 'the late allow started nothing')
  assert.ok(collabPlan(r.turns[1]) && noPolicy(r.turns[1]) && textOf(r.turns[1]) === 'rather this')
  assert.equal(r.of('_puppeteer_mode_changed').length, 0)
})

for (const [label, how] of [['interrupt', 'interrupt'], ['abort', 'abort'], ['closed input', 'end']]) {
  await check(`withdraw on ${label}`, async () => {
    const r = await session(`withdraw-${how}`, {}, async ({ send, waitFor, end }) => {
      send(prompt('plan it', 'plan'))
      const req = await waitFor(isType('_puppeteer_permission_request'))
      if (how === 'end') end()
      else send({ type: how })
      const gone = await waitFor(isType('_puppeteer_permission_cancelled'))
      assert.equal(gone.requestId, req.requestId)
    })
    assert.equal(r.turns.length, 1)
  })
}

// AC-5, AC-6: a mode on the prompt line switches the next turn and the later ones.
await check('mid-session switch', async () => {
  const r = await session('switch', {
    PUPPETEER_PERMISSION_MODE: 'default',
    PUPPETEER_FIXTURE_COMPLETE_MS: '200',
    PUPPETEER_FIXTURE_CONFIG: JSON.stringify({ sandbox_workspace_write: { network_access: true } }),
  }, async ({ send, waitFor }) => {
    send(prompt('a', 'acceptEdits'))
    await waitFor(isType('result'))
    send(prompt('b', 'acceptEdits'))
    await waitFor(isType('result'), 2)
    send(prompt('c', 'plan'))
    // Sent while `c` is in flight: `c` keeps Plan, `d` runs in Manual.
    await sleep(50)
    send(prompt('d', 'default'))
    await waitFor(isType('result'), 4)
  })
  const [a, b, c, d] = r.turns
  assert.ok(a.approvalPolicy === 'on-request' && !('sandboxPolicy' in a) && !a.collaborationMode, JSON.stringify(a))
  assert.ok(noPolicy(b) && !b.collaborationMode, JSON.stringify(b))
  assert.ok(c.approvalPolicy === 'never' && c.sandboxPolicy?.type === 'readOnly' && collabPlan(c) && textOf(c) === 'c', JSON.stringify(c))
  assert.ok(d.approvalPolicy === 'untrusted' && d.sandboxPolicy?.networkAccess === true && d.collaborationMode?.mode === 'default' && textOf(d) === 'd', JSON.stringify(d))
  assert.ok(!r.turns.some(bareObject))
  assert.deepEqual(r.of('_puppeteer_mode_changed').map((m) => m.mode), ['acceptEdits', 'plan', 'default'])
  assert.equal(r.of('_puppeteer_permission_request').length, 0, 'no plan item, no review')
})

// AC-8: a refused switch keeps the mode in force, starts no implementing turn.
await check('refused policy', async () => {
  const r = await session('refused', { PUPPETEER_FIXTURE_REFUSE_TURN_POLICY: '1' }, async ({ send, waitFor }) => {
    send(prompt('plan it', 'plan'))
    const req = await waitFor(isType('_puppeteer_permission_request'))
    send({ type: 'permission_response', requestId: req.requestId, decision: 'allow', origin: 'local' })
    await waitFor(isType('_puppeteer_turn_failed'))
    send(prompt('edit', 'acceptEdits'))
    await waitFor(isType('_puppeteer_turn_failed'), 2)
  })
  assert.ok(r.of('_puppeteer_error').some((m) => /turn\/start failed/.test(m.error)), JSON.stringify(r.of('_puppeteer_error')))
  assert.ok(!r.msgs.some((m) => m.type === 'user' && m.isSynthetic), 'no injected row')
  assert.deepEqual(r.of('_puppeteer_mode_changed').map((m) => m.mode), ['plan', 'plan'])
  assert.equal(r.of('result').length, 1, 'only the plan turn ran')
})

// A codex that needs the policy on every turn (below 0.133): after leaving a
// Plan (read-only) start, later turns keep the run's extra folders.
await check('policy on every turn keeps the roots after Plan', async () => {
  const r = await session('every-turn', {
    PUPPETEER_CODEX_VERSION: '0.120.0',
    PUPPETEER_ADDITIONAL_DIRS: JSON.stringify(['/extra']),
    PUPPETEER_FIXTURE_CONFIG: JSON.stringify({ sandbox_workspace_write: { writable_roots: ['/u'] } }),
  }, async ({ send, waitFor }) => {
    send(prompt('plan it', 'plan'))
    const req = await waitFor(isType('_puppeteer_permission_request'))
    send({ type: 'permission_response', requestId: req.requestId, decision: 'allow', origin: 'local' })
    await waitFor(isType('result'), 2)
    send(prompt('more'))
    await waitFor(isType('result'), 3)
  })
  const [planTurn, , later] = r.turns
  assert.deepEqual(planTurn.sandboxPolicy, { type: 'readOnly' })
  assert.equal(later.approvalPolicy, 'untrusted')
  assert.deepEqual(later.sandboxPolicy, { type: 'workspaceWrite', writableRoots: ['/u', '/extra'] })
})

await check('config/read failure refuses the switch', async () => {
  const r = await session('config-fail', { PUPPETEER_FIXTURE_CONFIG_FAIL: '1' }, async ({ send, waitFor }) => {
    send(prompt('plan it', 'plan'))
    const req = await waitFor(isType('_puppeteer_permission_request'))
    send({ type: 'permission_response', requestId: req.requestId, decision: 'allow', origin: 'local' })
    await waitFor(isType('_puppeteer_turn_failed'))
  })
  assert.equal(r.turns.length, 1, 'nothing sent without the user\'s network setting')
  assert.ok(r.of('_puppeteer_error').some((m) => /config\/read failed/.test(m.error)))
  assert.deepEqual(r.of('_puppeteer_mode_changed').map((m) => m.mode), ['plan'])
  assert.ok(!r.msgs.some((m) => m.type === 'user' && m.isSynthetic))
})

await check('refused collaboration mode', async () => {
  const r = await session('refuse-collab', { PUPPETEER_FIXTURE_REFUSE_COLLAB: '1' }, async ({ send, waitFor }) => {
    send(prompt('plan it', 'plan'))
    await waitFor(isType('result'))
    send(prompt('again', 'plan'))
    await waitFor(isType('result'), 2)
  })
  assert.equal(r.turns.length, 3, 'retried once without it, then never sent again')
  assert.ok(r.turns[0].collaborationMode && !r.turns[1].collaborationMode && !r.turns[2].collaborationMode)
  assert.ok(r.of('_puppeteer_log').some((m) => m.level === 'warn' && /plan collaboration mode/.test(m.text)))
  assert.equal(r.of('_puppeteer_error').length, 0)
})

// AC-10: no prompt in a tool-less session or one that ends with its turn;
// an unattended (turn-limited) one still asks the user.
await check('no prompt without tools', async () => {
  const r = await session('no-tools', { PUPPETEER_CODEX_NO_TOOLS: '1', PUPPETEER_FIXTURE_PLAN_ALWAYS: '1' }, async ({ send, waitFor }) => {
    send(prompt('translate', 'default'))
    await waitFor(isType('result'))
    await sleep(100)
  })
  assert.equal(r.of('_puppeteer_permission_request').length, 0)
  assert.ok(!r.turns[0].collaborationMode && noPolicy(r.turns[0]), JSON.stringify(r.turns[0]))
  assert.equal(r.of('_puppeteer_mode_changed').length, 0)
})

await check('no prompt when the session ends with the turn', async () => {
  const r = await session('not-open', { PUPPETEER_CODEX_KEEP_OPEN: '' }, async ({ send, waitFor, exited }) => {
    send(prompt('plan it'))
    await waitFor(isType('result'))
    await exited
  })
  assert.equal(r.of('_puppeteer_permission_request').length, 0)
})

await check('unattended plan run still asks', async () => {
  const r = await session('unattended', { PUPPETEER_MAX_TURNS: '5' }, async ({ send, waitFor }) => {
    send(prompt('plan it'))
    await waitFor(isType('_puppeteer_permission_request'))
    await sleep(300)
  })
  assert.equal(r.of('_puppeteer_permission_request').length, 1)
  assert.equal(r.turns.length, 1, 'nothing answered it')
})

// A resumed thread outside Plan gets no collaboration mode (it would override
// the thread's effort and instructions) — unless the broker says its last turn
// ran in Plan: then `default` ends the Plan template once, with the thread's effort.
const twoTurns = async ({ send, waitFor }) => {
  send(prompt('one'))
  await waitFor(isType('result'))
  send(prompt('two'))
  await waitFor(isType('result'), 2)
}
await check('resumed non-Plan thread gets no collaboration mode', async () => {
  const r = await session('resume-default', { PUPPETEER_PERMISSION_MODE: 'default', PUPPETEER_RESUME_SESSION: 'thr-old', PUPPETEER_FIXTURE_THREAD_EFFORT: 'high' }, twoTurns)
  assert.equal(r.turns.length, 2)
  assert.ok(r.turns.every((p) => !('collaborationMode' in p)), JSON.stringify(r.turns))
})

await check('resumed from Plan ends it once, with the thread\'s effort', async () => {
  const r = await session('resume-from-plan', {
    PUPPETEER_PERMISSION_MODE: 'default', PUPPETEER_RESUME_SESSION: 'thr-old',
    PUPPETEER_CODEX_RESUMED_FROM_PLAN: '1', PUPPETEER_FIXTURE_THREAD_EFFORT: 'high',
  }, twoTurns)
  assert.deepEqual(r.turns[0].collaborationMode, { mode: 'default', settings: { model: 'fixture', reasoning_effort: 'high', developer_instructions: null } })
  assert.ok(!r.turns[1].collaborationMode)
})

await check('collaboration effort: the run\'s pick over the thread\'s', async () => {
  const r = await session('collab-effort', { PUPPETEER_CODEX_EFFORT: 'low', PUPPETEER_FIXTURE_THREAD_EFFORT: 'high' }, async ({ send, waitFor }) => {
    send(prompt('plan it'))
    await waitFor(isType('_puppeteer_permission_request'))
  })
  assert.equal(r.turns[0].collaborationMode?.settings.reasoning_effort, 'low')
  assert.equal(r.turns[0].effort, 'low')
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ ...checks, pass }))
process.exit(pass ? 0 : 1)
