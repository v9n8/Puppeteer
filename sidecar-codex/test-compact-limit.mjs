// The auto-compact ceiling on Codex: the broker's PUPPETEER_CODEX_COMPACT_LIMIT
// (a size such as 400k) reaches codex as `-c model_auto_compact_token_limit=<n>`
// before `app-server`, as a whole number of tokens. Unset, tool-less or not a
// size: nothing is passed (a bad value would stop the app-server), and the
// session still starts.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { compactLimitArgs } from './codex-config.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')
const KEY = 'model_auto_compact_token_limit'

const baseEnv = { ...process.env }
for (const k of [
  'PUPPETEER_VERIFY_ON_STOP', 'PUPPETEER_UNWATCHED', 'PUPPETEER_MAX_TURNS', 'PUPPETEER_ADDITIONAL_DIRS',
  'PUPPETEER_CODEX_COMPACT_LIMIT', 'PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION', 'PUPPETEER_CODEX_KEEP_OPEN',
  'PUPPETEER_CODEX_MCP', 'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_CODEX_VERSION', 'PUPPETEER_FIXTURE_ITEMS',
  'PUPPETEER_FIXTURE_RPC', 'PUPPETEER_FIXTURE_SLASH',
]) delete baseEnv[k]

const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

function run(name, env = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-compact-${name}-`))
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
        PUPPETEER_FIXTURE_USAGE: JSON.stringify({ turns: [{}] }),
        ...env,
      },
    })
    groups.add(child.pid)
    const out = []
    let buf = ''
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        out.push(msg)
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
      }
    })
    child.stderr.on('data', () => {})
    const timer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL') } catch {} }, 8000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      const text = existsSync(log) ? readFileSync(log, 'utf8') : ''
      const lines = text.split('\n').filter(Boolean).map((l) => JSON.parse(l))
      resolve({
        code,
        argv: lines.find((l) => l.argv?.includes('app-server'))?.argv ?? null,
        requestText: lines.filter((l) => l.method).map((l) => JSON.stringify(l)).join('\n'),
        results: out.filter((m) => m.type === 'result'),
        warns: out.filter((m) => m.type === '_puppeteer_log' && m.level === 'warn').map((m) => m.text),
      })
    })
  })
}

const failures = []
const check = (name, ok, detail) => { if (!ok) failures.push(`${name}: ${JSON.stringify(detail)}`) }
// `-c <KEY>=<n>` as one pair, before app-server.
const passed = (argv, n) => {
  const i = argv?.indexOf(`${KEY}=${n}`) ?? -1
  return i > 0 && argv[i - 1] === '-c' && i < argv.indexOf('app-server')
}
const mentions = (r) => (r.argv ?? []).some((a) => a.includes(KEY)) || r.requestText.includes(KEY)

// AC-20, AC-21: sizes become whole token counts.
for (const [raw, n] of [['400k', 400000], ['300k', 300000], ['1M', 1000000], ['250000', 250000]]) {
  const r = await run(`size-${raw}`, { PUPPETEER_CODEX_COMPACT_LIMIT: raw })
  check(`${raw} → -c ${KEY}=${n}`, passed(r.argv, n) && r.results.length === 1 && r.code === 0, r.argv)
}

// AC-22: Off (unset) → nowhere.
{
  const r = await run('off')
  check('unset → no key in argv or requests', r.argv && !mentions(r) && r.results.length === 1, r.argv)
}

// AC-23: a tool-less session never gets it.
{
  const r = await run('no-tools', { PUPPETEER_CODEX_COMPACT_LIMIT: '400k', PUPPETEER_CODEX_NO_TOOLS: '1' })
  check('tool-less → no key', r.argv && !mentions(r), r.argv)
}

// Not a size, or below the floor (codex never raises a low limit): nothing
// passed, one warn line, the session runs.
for (const [name, raw] of [['bad', 'abc'], ['low', '1k']]) {
  const r = await run(name, { PUPPETEER_CODEX_COMPACT_LIMIT: raw })
  check(`${raw} → no key, a warning, the turn runs`, r.argv && !mentions(r) && r.warns.length === 1 && r.results.length === 1 && r.code === 0, { argv: r.argv, warns: r.warns })
}

// Unit: the parse.
for (const [raw, want] of [['1m', ['-c', `${KEY}=1000000`]], ['400K', ['-c', `${KEY}=400000`]], ['100k', ['-c', `${KEY}=100000`]], ['100000', ['-c', `${KEY}=100000`]]]) {
  const got = compactLimitArgs({ PUPPETEER_CODEX_COMPACT_LIMIT: raw }, false, () => {})
  check(`parse ${raw}`, JSON.stringify(got) === JSON.stringify(want), got)
}
for (const raw of ['abc', '0', '04k', '1.5M', '400 k', '400kb', '-1', '99999999999999999k', '7', '1k', '99k', '99999']) {
  const warned = []
  const got = compactLimitArgs({ PUPPETEER_CODEX_COMPACT_LIMIT: raw }, false, (t, l) => warned.push(l))
  check(`reject ${raw}`, got.length === 0 && warned.length === 1 && warned[0] === 'warn', { got, warned })
}
check('empty → nothing, no warning', compactLimitArgs({ PUPPETEER_CODEX_COMPACT_LIMIT: '' }, false, () => failures.push('warned on empty')).length === 0, '')

console.log(JSON.stringify({ failures, pass: failures.length === 0 }))
process.exit(failures.length ? 1 : 0)
