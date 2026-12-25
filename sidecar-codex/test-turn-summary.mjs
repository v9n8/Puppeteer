// Reasoning summaries (TR-10): turn/start carries `summary: "auto"` unless the
// user's Codex config sets model_reasoning_summary, the session has no tools, or
// the config cannot be read; a Codex that refuses the field gets it taken off.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync, existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { createTurnSummary, summaryFor } from './turn-summary.mjs'
import { createModes } from './mode-switch.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-framing.mjs')
const failures = []
const check = (name, ok, extra) => { if (!ok) failures.push(`${name}${extra ? ` — ${extra}` : ''}`) }

// Pure decision.
check('default config -> auto', summaryFor({ noTools: false, config: {} }) === 'auto')
check('config none wins', summaryFor({ noTools: false, config: { model_reasoning_summary: 'none' } }) === undefined)
check('no tools -> unset', summaryFor({ noTools: true, config: {} }) === undefined)
check('null config -> unset', summaryFor({ noTools: false, config: null }) === undefined)
check('string config -> unset', summaryFor({ noTools: false, config: 'x' }) === undefined)

// Resend without `summary` only when the refusal names it as the unknown field.
async function resends(message) {
  const sent = []
  const ts = createTurnSummary({ noTools: false, cwd: '/', request: async () => ({ result: { config: {} } }), note: () => {}, refused: (r) => !!r?.error })
  await ts.send({}, async (p) => { sent.push({ ...p }); return sent.length === 1 ? { error: { code: -32600, message } } : { result: {} } })
  return sent.length === 2 && !('summary' in sent[1])
}
check('refusal naming summary -> resend', await resends('Invalid request: unknown field `summary`'))
check('refusal quoting "summary" -> resend', await resends('Invalid params: unknown field "summary"'))
check('another field refused, summary only listed -> no resend',
  !(await resends('Invalid request: unknown field `approvalPolicy`, expected one of `threadId`, `input`, `summary`, `effort`')))
check('refusal without the field name -> no resend', !(await resends('Invalid params')))

// A mode switch on a turn/start refused only for `summary` (then resent) reports
// the new mode once, not the old one first (the chip would flicker).
async function modeReports(message) {
  const reports = []
  let starts = 0
  const request = async (method) => {
    if (method === 'config/read') return { result: { config: {} } }
    return ++starts === 1 ? { error: { code: -32602, message } } : { result: { turn: { id: 't' } } }
  }
  const modes = createModes({ initial: 'default', noTools: false, env: {}, cwd: '/w', request, note: () => {}, ctrl: (type, p) => { if (type === '_puppeteer_mode_changed') reports.push(p.mode) }, resumedFromPlan: false })
  const ts = createTurnSummary({ noTools: false, cwd: '/w', request, note: () => {}, refused: (r) => !!r?.error })
  await ts.send({ threadId: 't', input: [] }, (p, o) => modes.turnStart(p, 'acceptEdits', { ...o }))
  return reports
}
const resentReports = await modeReports('Invalid params: unknown field `summary`')
check('summary refused on a switch -> one report, the new mode', JSON.stringify(resentReports) === '["acceptEdits"]', JSON.stringify(resentReports))
const otherReports = await modeReports('Invalid params: unknown field `approvalPolicy`')
check('another refusal on a switch (not resent) -> the old mode, once', JSON.stringify(otherReports) === '["default"]', JSON.stringify(otherReports))

function runSidecar(name, env, prompts) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-summary-${name}-`))
  const rpcOut = join(work, 'rpc.ndjson')
  // None of the caller's PUPPETEER_* / GIT_CONFIG_*: a shell inside a Puppeteer session carries
  // the session's own (resume id, extra folders…).
  const childEnv = { ...process.env }
  for (const k of Object.keys(childEnv)) if (/^PUPPETEER_|^GIT_CONFIG_(COUNT|PARAMETERS|KEY_\d+|VALUE_\d+)$/.test(k)) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: { ...childEnv, PUPPETEER_PERMISSION_MODE: 'default', PUPPETEER_CODEX_PATH: fixture, PUPPETEER_FRAMING_RPC_OUT: rpcOut, PUPPETEER_FIXTURE_COMPLETE_MS: '100', ...env },
    })
    let buf = ''
    child.stdout.on('data', (d) => { buf += d })
    for (const text of prompts) child.stdin.write(JSON.stringify({ type: 'prompt', text }) + '\n')
    setTimeout(() => {
      try { child.kill() } catch {}
      const rpc = existsSync(rpcOut)
        ? readFileSync(rpcOut, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l))
        : []
      const warns = [], results = []
      for (const l of buf.split('\n')) {
        try {
          const o = JSON.parse(l)
          if (o.type === '_puppeteer_log' && o.level === 'warn') warns.push(o.text)
          if (o.type === 'result') results.push(o.subtype)
        } catch {}
      }
      resolve({ rpc, turns: rpc.filter((r) => r.method === 'turn/start').map((r) => r.params), warns, results })
    }, 2000)
  })
}
const reads = (r) => r.rpc.filter((x) => x.method === 'config/read').length

const normal = await runSidecar('normal', { PUPPETEER_CODEX_EFFORT: 'high' }, ['one'])
check('normal: one turn', normal.turns.length === 1, JSON.stringify(normal.turns))
check('normal: summary auto', normal.turns[0]?.summary === 'auto', JSON.stringify(normal.turns[0]))
check('normal: effort/thread/input kept', normal.turns[0]?.effort === 'high' && !!normal.turns[0]?.threadId && !!normal.turns[0]?.input)

const none = await runSidecar('none', { PUPPETEER_FIXTURE_CONFIG: '{"model_reasoning_summary":"none"}' }, ['one'])
check('config none: summary absent', none.turns.length === 1 && !('summary' in none.turns[0]))

const noTools = await runSidecar('notools', { PUPPETEER_CODEX_NO_TOOLS: '1' }, ['one'])
check('no tools: summary absent', noTools.turns.length === 1 && !('summary' in noTools.turns[0]))
check('no tools: no config/read', reads(noTools) === 0)

const fail = await runSidecar('fail', { PUPPETEER_FIXTURE_CONFIG_FAIL: '1' }, ['one', 'two'])
check('config fail: two turns without summary', fail.turns.length === 2 && fail.turns.every((p) => !('summary' in p)), JSON.stringify(fail.turns))
check('config fail: one read', reads(fail) === 1, String(reads(fail)))
check('config fail: one warn', fail.warns.filter((w) => /config\/read failed/.test(w)).length === 1, JSON.stringify(fail.warns))

// A read that answers no config object: the same as a failed read.
const empty = await runSidecar('empty', { PUPPETEER_FIXTURE_CONFIG: 'null' }, ['one'])
check('config not an object: summary absent', empty.turns.length === 1 && !('summary' in empty.turns[0]), JSON.stringify(empty.turns))
check('config not an object: one warn', empty.warns.filter((w) => /config\/read failed \(no config\)/.test(w)).length === 1, JSON.stringify(empty.warns))

const refuse = await runSidecar('refuse', { PUPPETEER_FIXTURE_REFUSE_SUMMARY: '1' }, ['one', 'two'])
check('refused: 3 turn/start (with, without, without)', refuse.turns.length === 3 && 'summary' in refuse.turns[0] && !('summary' in refuse.turns[1]) && !('summary' in refuse.turns[2]), JSON.stringify(refuse.turns))
check('refused: each prompt ends success', refuse.results.join() === 'success,success', JSON.stringify(refuse.results))
check('refused: one warn', refuse.warns.filter((w) => /reasoning summaries/.test(w)).length === 1, JSON.stringify(refuse.warns))

if (failures.length) { console.error('FAIL\n' + failures.join('\n')); process.exit(1) }
console.log('turn-summary: ok')
