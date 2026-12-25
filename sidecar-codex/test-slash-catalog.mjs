// The Codex `/` list (slash-catalog.mjs, codex-prompts.mjs): the init event
// carries the built-ins, the skills of skills/list, the plugins of plugin/list
// (only when the run does not turn plugins off) and the custom prompts of
// $CODEX_HOME/prompts and <cwd>/.codex/prompts, each with its source. A list
// that is slow never holds the session start: it follows as a
// `system/slash_commands` event, as does a refresh. `/prompt args` is sent as
// the prompt's expanded text; anything else is sent as typed.
import { execFileSync, spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { MAX_PROMPT_BYTES, expandPrompt, matchPromptCall, parsePromptFile, readCapped, readPromptDirs, splitArgs } from './codex-prompts.mjs'
import { createSlashCatalog, pluginsTurnedOff } from './slash-catalog.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const isWin = process.platform === 'win32'

const baseEnv = { ...process.env }
for (const k of [
  'PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS',
  'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_STYLE', 'PUPPETEER_CODEX_MCP',
  'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_CODEX_VERSION', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC',
  'PUPPETEER_FIXTURE_SLASH', 'PUPPETEER_FIXTURE_UNKNOWN', 'PUPPETEER_FIXTURE_REFUSE',
  'PUPPETEER_FIXTURE_LISTS', 'PUPPETEER_FIXTURE_LISTS_FILE', 'PUPPETEER_CODEX_RPC_TIMEOUT_SCALE', 'CODEX_HOME',
]) delete baseEnv[k]

const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

const skillsReply = { data: [{ cwd: '/x', skills: [
  { name: 'tidy', description: 'Tidy up', scope: 'user', enabled: true },
  { name: 'ship', description: 'Ship it', scope: 'repo', enabled: true },
  { name: 'off', scope: 'user', enabled: false },
] }] }
const pluginsReply = { plugins: [{ name: 'linear', description: 'Linear', installed: true, enabled: true }, { name: 'gone', installed: false }] }

// A work dir (the run's cwd) and a CODEX_HOME, each with the prompt files given.
function dirs(name, { userPrompts = {}, projectPrompts = {} } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-catalog-${name}-`))
  const home = join(work, 'codex-home')
  mkdirSync(home)
  const put = (dir, files) => {
    if (!Object.keys(files).length) return
    mkdirSync(dir, { recursive: true })
    for (const [f, text] of Object.entries(files)) writeFileSync(join(dir, f), text)
  }
  put(join(home, 'prompts'), userPrompts)
  put(join(work, 'project', '.codex', 'prompts'), projectPrompts)
  mkdirSync(join(work, 'project'), { recursive: true })
  return { work, home, cwd: join(work, 'project') }
}

// Runs the sidecar; `prompts` are sent once it is ready, stdin closes once each
// ended (or after `holdMs` when there are none). `onMessage(msg, { send, close })`.
function run(name, { env = {}, prompts = [], holdMs = 600, onMessage, dir = dirs(name) } = {}) {
  const log = join(dir.work, 'fixture.log')
  const started = Date.now()
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: dir.cwd,
      stdio: ['pipe', 'pipe', 'pipe'],
      detached: true,
      env: {
        ...baseEnv,
        CODEX_HOME: dir.home,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
        PUPPETEER_CODEX_KEEP_OPEN: '1',
        PUPPETEER_FIXTURE_ITEMS: '[]',
        PUPPETEER_FIXTURE_LOG: log,
        ...env,
      },
    })
    groups.add(child.pid)
    const out = []
    let ended = 0
    let buf = ''
    const send = (cmd) => { try { child.stdin.write(JSON.stringify(cmd) + '\n') } catch {} }
    const close = () => { try { child.stdin.end() } catch {} }
    child.stdout.on('data', (d) => {
      buf += d
      let nl
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
        let msg
        try { msg = JSON.parse(line) } catch { continue }
        msg.at = Date.now() - started
        out.push(msg)
        if (msg.type === '_puppeteer_ready') {
          for (const p of prompts) send({ type: 'prompt', text: p })
          if (!prompts.length && !onMessage) setTimeout(close, holdMs)
        }
        onMessage?.(msg, { send, close })
        if ((msg.type === 'result' || msg.type === '_puppeteer_turn_failed') && ++ended === prompts.length) setTimeout(close, 200)
      }
    })
    child.stderr.on('data', () => {})
    const timer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL') } catch {} }, 10_000)
    child.on('exit', (code) => {
      clearTimeout(timer)
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      const requests = existsSync(log)
        ? readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((e) => e.method)
        : []
      resolve({ out, requests, code })
    })
  })
}

const calls = (r, method) => r.requests.filter((e) => e.method === method)
const turnTexts = (r) => calls(r, 'turn/start').map((e) => e.params.input?.[0]?.text)
const warns = (r) => r.out.filter((m) => m.type === '_puppeteer_log' && m.level === 'warn').map((m) => m.text)
const init = (r) => r.out.find((m) => m.type === 'system' && m.subtype === 'init')
const listEvents = (r) => r.out.filter((m) => m.type === 'system' && m.subtype === 'slash_commands')
const meta = (m) => (m.slash_command_meta || []).map((e) => `${e.name}:${e.source}`)

// A catalog over a fake app-server: `replies[method]` is a reply, a function of
// the call count, or 'hang'.
function fakeCatalog(replies, opts = {}) {
  const seen = []
  const warned = []
  const emitted = []
  const request = (method, params) => {
    seen.push({ method, params })
    let reply = replies[method]
    if (typeof reply === 'function') reply = reply(seen.filter((s) => s.method === method).length)
    if (reply === 'hang') return new Promise(() => {})
    if (reply instanceof Error) return Promise.reject(reply)
    return Promise.resolve(reply ?? { result: {} })
  }
  const catalog = createSlashCatalog({
    request, caps: {}, cwd: '/nowhere/project', codexHome: '/nowhere/home',
    warn: (t) => warned.push(t), emit: (c) => emitted.push(c), timeoutMs: 100, initWaitMs: 50, ...opts,
  })
  return { catalog, seen, warned, emitted }
}

const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.stack || e.message}`) }
}

// ── pure: prompt files and expansion (rules UNVERIFIED, see codex-prompts.mjs) ──

await check('Expansion table', () => {
  const table = [
    ['all: $ARGUMENTS', 'a b  c', 'all: a b c'],
    ['$1-$2-$9.', 'x y', 'x-y-.'],
    ['[$1] [$2]', '"a b" c', '[a b] [c]'],
    ['cost $$5 for $1', 'x', 'cost $5 for x'],
    ['$$1 is $1', 'x', '$1 is x'],
    ['keep $FOO and $10 and $0', 'x', 'keep $FOO and $10 and $0 x'],
    ['keep $FOO $1', 'FOO=bar', 'keep $FOO FOO=bar'],
    ['no placeholder', 'some args', 'no placeholder some args'],
    ['no placeholder', '', 'no placeholder'],
    ['$ARGUMENTS', '', ''],
  ]
  for (const [body, rest, want] of table) assert.equal(expandPrompt(body, rest), want, `${body} / ${rest}`)
  assert.deepEqual(splitArgs('  a "b c"  d '), ['a', 'b c', 'd'])
  assert.deepEqual(splitArgs(''), [])
  assert.deepEqual(matchPromptCall('  /fix-it  now please '), { name: 'fix-it', rest: 'now please' })
  assert.deepEqual(matchPromptCall('/a'), { name: 'a', rest: '' })
  for (const t of ['hello', 'say /a', '/', '/ a', '']) assert.equal(matchPromptCall(t), null, t)
})

await check('Claude argument expansion preserves raw arguments, missing positions and escapes', () => {
  assert.equal(expandPrompt('$0 / $ARGUMENTS[1] / $ARGUMENTS', "'two words' staging", 'claude'),
    "two words / staging / 'two words' staging")
  assert.equal(expandPrompt(String.raw`\$0 = $0, second = $1`, '"$ARGUMENTS"', 'claude'),
    '$0 = $ARGUMENTS, second = $1')
  assert.equal(expandPrompt('Missing $1', 'first', 'claude'), 'Missing $1\n\nARGUMENTS: first')
})

await check('Front matter: description and argument hint read, block stripped; unclosed is invalid', () => {
  const p = parsePromptFile('---\ndescription: "Fix a bug"\nargument-hint: [issue]\n---\nFix $1 now.\n')
  assert.deepEqual(p, { body: 'Fix $1 now.\n', description: 'Fix a bug', argumentHint: '[issue]' })
  assert.deepEqual(parsePromptFile('Plain $ARGUMENTS'), { body: 'Plain $ARGUMENTS', description: undefined, argumentHint: undefined })
  assert.throws(() => parsePromptFile('---\ndescription: x\nbody'), /invalid front matter/)
})

await check('Prompt dirs: project overrides user, bad file skipped with a warning, missing dir quiet', async () => {
  const d = dirs('pure-dirs', {
    userPrompts: { 'a.md': 'user a', 'b.md': '---\ndescription: B\n---\nuser b', 'bad.md': '---\nopen', 'notes.txt': 'x' },
    projectPrompts: { 'a.md': 'project a' },
  })
  const warned = []
  const got = await readPromptDirs([
    { dir: join(d.home, 'prompts'), source: 'prompt' },
    { dir: join(d.cwd, '.codex', 'prompts'), root: d.cwd, source: 'prompt' },
    { dir: join(d.work, 'missing'), root: d.work, source: 'prompt' },
  ], (t) => warned.push(t))
  assert.deepEqual(got.map((p) => [p.name, p.body, p.description]).sort(), [['a', 'project a', undefined], ['b', 'user b', 'B']])
  assert.equal(warned.length, 2)
  assert.match(warned[0], /bad\.md/)
  assert.equal(warned[1], `prompt /a in ${join(d.cwd, '.codex', 'prompts')} overrides the one in ${join(d.home, 'prompts')}`)
})

await check('Prompt dirs: an override is warned with both folders; distinct names are not', async () => {
  const d = dirs('pure-override', { userPrompts: { 'deploy.md': 'user deploy', 'mine.md': 'm' }, projectPrompts: { 'deploy.md': 'repo deploy', 'theirs.md': 't' } })
  const warned = []
  const got = await readPromptDirs([
    { dir: join(d.home, 'prompts'), source: 'prompt' },
    { dir: join(d.cwd, '.codex', 'prompts'), root: d.cwd, source: 'prompt' },
  ], (t) => warned.push(t))
  assert.deepEqual(got.filter((p) => p.name === 'deploy').map((p) => p.body), ['repo deploy'])
  assert.equal(warned.length, 1)
  assert.match(warned[0], /^prompt \/deploy in /)
  assert.ok(warned[0].includes(join(d.home, 'prompts')) && warned[0].includes(join(d.cwd, '.codex', 'prompts')))
  const plain = dirs('pure-distinct', { userPrompts: { 'mine.md': 'm' }, projectPrompts: { 'theirs.md': 't' } })
  const quiet = []
  await readPromptDirs([
    { dir: join(plain.home, 'prompts'), source: 'prompt' },
    { dir: join(plain.cwd, '.codex', 'prompts'), root: plain.cwd, source: 'prompt' },
  ], (t) => quiet.push(t))
  assert.deepEqual(quiet, [])
})

await check('The fixture with no mode answers skills/list and plugin/list at once', async () => {
  const child = spawn('node', [join(here, 'test-fixture-app-server.mjs')], { env: baseEnv, stdio: ['pipe', 'pipe', 'ignore'] })
  try {
    const replies = new Map()
    let buf = ''
    const both = new Promise((resolve) => {
      child.stdout.on('data', (chunk) => {
        buf += chunk
        let nl
        while ((nl = buf.indexOf('\n')) >= 0) {
          const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
          try { const m = JSON.parse(line); if (m.id !== undefined) replies.set(m.id, m) } catch {}
        }
        if (replies.has(1) && replies.has(2)) resolve()
      })
    })
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'skills/list', params: {} }) + '\n')
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'plugin/list', params: {} }) + '\n')
    let timer
    await Promise.race([both, new Promise((_, rej) => { timer = setTimeout(() => rej(new Error('no list replies within 1 s')), 1000) })])
    clearTimeout(timer)
    assert.deepEqual(replies.get(1).result, {})
    assert.deepEqual(replies.get(2).result, {})
  } finally {
    child.kill('SIGKILL')
  }
})

await check('Prompt dirs: FIFO or outside symlink, oversized file skipped by name; normal file and in-folder symlink kept', async () => {
  const d = dirs('pure-unsafe', { userPrompts: { 'ok.md': 'fine', 'big.md': 'x'.repeat(MAX_PROMPT_BYTES + 1) } })
  const pdir = join(d.home, 'prompts')
  const outside = join(d.work, 'secret.md')
  writeFileSync(outside, 'secret')
  symlinkSync(outside, join(pdir, 'out.md'))
  symlinkSync(join(pdir, 'ok.md'), join(pdir, 'alias.md'))
  // No FIFO (mkfifo) on Windows; the other files are still checked there.
  if (isWin) {
    console.log('::notice::test-slash-catalog: FIFO prompt file (pipe.md) case skipped on Windows (no mkfifo)')
  } else {
    const fifo = join(d.work, 'pipe')
    execFileSync('mkfifo', [fifo])
    symlinkSync(fifo, join(pdir, 'pipe.md'))
  }
  const warned = []
  let timer
  const got = await Promise.race([
    readPromptDirs([{ dir: pdir, source: 'prompt' }], (t) => warned.push(t)),
    new Promise((_, rej) => { timer = setTimeout(() => rej(new Error('readPromptDirs hung')), 3000) }),
  ])
  clearTimeout(timer)
  assert.deepEqual(got.map((p) => p.name).sort(), ['alias', 'ok'])
  const skipped = isWin ? ['out.md', 'big.md'] : ['out.md', 'big.md', 'pipe.md']
  assert.equal(warned.length, skipped.length)
  for (const n of skipped) assert.equal(warned.filter((t) => t.includes(n)).length, 1)
  assert.ok(warned.every((t) => !t.includes('secret') && !t.includes('xxxx')))
})

await check('Prompt dirs: a project prompts folder symlinked outside the cwd is skipped; a user one symlinked outside CODEX_HOME is kept', async () => {
  const d = dirs('pure-dirlink')
  const outside = join(d.work, 'outside')
  mkdirSync(outside)
  writeFileSync(join(outside, 'notes.md'), 'top secret\n')
  mkdirSync(join(d.cwd, '.codex'))
  symlinkSync('../../outside', join(d.cwd, '.codex', 'prompts'))
  mkdirSync(join(d.work, 'dotfiles'))
  writeFileSync(join(d.work, 'dotfiles', 'mine.md'), 'mine')
  symlinkSync('../dotfiles', join(d.home, 'prompts'))
  const warned = []
  const got = await readPromptDirs([
    { dir: join(d.home, 'prompts'), source: 'prompt' },
    { dir: join(d.cwd, '.codex', 'prompts'), root: d.cwd, source: 'prompt' },
  ], (t) => warned.push(t))
  assert.deepEqual(got.map((p) => p.name), ['mine'])
  assert.equal(warned.length, 1)
  assert.match(warned[0], /points outside/)
  assert.ok(!warned[0].includes('top secret'))
})

await check('Prompt read is bounded by the handle, not the earlier stat', async () => {
  // A handle whose stat says small but whose content never ends, like a file
  // swapped for /dev/zero after the size check.
  let delivered = 0
  const endless = {
    stat: async () => ({ isFile: () => true, size: 10 }),
    read: async (buf, off, len) => { const n = Math.min(len, 7); delivered += n; buf.fill(120, off, off + n); return { bytesRead: n } },
  }
  await assert.rejects(readCapped(endless, 100), /over 100 bytes/)
  assert.equal(delivered, 101)
  const short = { stat: async () => ({ isFile: () => true, size: 3 }), read: async (buf, off) => { if (off) return { bytesRead: 0 }; buf.write('abc'); return { bytesRead: 3 } } }
  assert.equal(await readCapped(short, 100), 'abc')
  await assert.rejects(readCapped({ stat: async () => ({ isFile: () => false, size: 0 }) }, 100), /not a regular file/)
})

// ── pure: the catalog ──

await check('Catalog lists skills and plugins with their sources', async () => {
  const { catalog, seen, warned } = fakeCatalog({ 'skills/list': { result: skillsReply }, 'plugin/list': { result: pluginsReply } })
  await catalog.load()
  const c = catalog.commands()
  assert.deepEqual(c.slash_commands, ['compact', 'review', 'tidy', 'ship', 'linear'])
  assert.deepEqual(meta(c), ['compact:builtin', 'review:builtin', 'tidy:global', 'ship:project', 'linear:plugin'])
  assert.equal(c.slash_command_meta[2].description, 'Tidy up')
  assert.deepEqual(seen.find((s) => s.method === 'skills/list').params, { cwds: ['/nowhere/project'] })
  assert.deepEqual(warned, [])
})

await check('A failing, malformed or hanging plugin/list drops only the plugins', async () => {
  for (const bad of [{ error: { code: -1, message: 'boom' } }, { result: { plugins: 'x' } }, 'hang', new Error('app-server gone')]) {
    const { catalog, warned } = fakeCatalog({ 'skills/list': { result: skillsReply }, 'plugin/list': bad })
    await catalog.load()
    assert.deepEqual(catalog.commands().slash_commands, ['compact', 'review', 'tidy', 'ship'], JSON.stringify(bad))
    assert.equal(warned.length, 1, JSON.stringify(bad))
    assert.match(warned[0], /plugin\/list/)
  }
})

await check('Plugins turned off: plugin/list is not called, no plugin listed', async () => {
  assert.equal(pluginsTurnedOff(['-c', 'features.apps=false', '-c', 'features.plugins=false', 'app-server']), true)
  assert.equal(pluginsTurnedOff(['-c', 'features.plugins=false', '-c', 'features.plugins=true']), false)
  assert.equal(pluginsTurnedOff(['app-server']), false)
  const { catalog, seen } = fakeCatalog({ 'skills/list': { result: skillsReply }, 'plugin/list': { result: pluginsReply } }, { pluginsOff: true })
  await catalog.load()
  assert.ok(!seen.some((s) => s.method === 'plugin/list'))
  assert.ok(!catalog.commands().slash_commands.includes('linear'))
})

await check('Caps off: neither list is called, built-ins only', async () => {
  const { catalog, seen, warned } = fakeCatalog({}, { caps: { 'skills/list': false, 'plugin/list': false } })
  await catalog.load()
  assert.deepEqual(seen, [])
  assert.deepEqual(catalog.commands().slash_commands, ['compact', 'review'])
  assert.deepEqual(warned, [])
})

await check('An unknown method is not asked again on refresh', async () => {
  const { catalog, seen, warned } = fakeCatalog({ 'skills/list': { error: { code: -32601, message: 'method not found' } }, 'plugin/list': { result: {} } })
  await catalog.load()
  await catalog.load()
  assert.equal(seen.filter((s) => s.method === 'skills/list').length, 1)
  assert.deepEqual(warned, [])
})

await check('A slow list does not hold start past its wait; the list follows as an event', async () => {
  const { catalog, emitted } = fakeCatalog({ 'skills/list': 'hang', 'plugin/list': { result: pluginsReply } }, { initWaitMs: 50, timeoutMs: 300 })
  const t0 = Date.now()
  await catalog.start()
  assert.ok(Date.now() - t0 < 250, `start took ${Date.now() - t0} ms`)
  assert.deepEqual(emitted, [])
  await new Promise((r) => setTimeout(r, 450))
  assert.equal(emitted.length, 1)
  assert.deepEqual(emitted[0].slash_commands, ['compact', 'review', 'linear'])
})

// ── the sidecar ──

await check('Init carries the skills with their sources; skills/list gets the cwd', async () => {
  const r = await run('skills', { env: { PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': skillsReply }) } })
  const i = init(r)
  assert.deepEqual(i.slash_commands, ['compact', 'review', 'tidy', 'ship'])
  assert.deepEqual(meta(i), ['compact:builtin', 'review:builtin', 'tidy:global', 'ship:project'])
  assert.deepEqual(calls(r, 'skills/list')[0].params, { cwds: [i.cwd] })
  assert.deepEqual(listEvents(r), [])
})

await check('A run with plugins turned off never asks plugin/list', async () => {
  const r = await run('plugins-off', { env: { PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': skillsReply, 'plugin/list': pluginsReply }) } })
  assert.ok(r.requests.some((e) => e.method === 'thread/start'))
  assert.ok(r.out.some((m) => m.type === '_puppeteer_ready'))
  assert.equal(calls(r, 'plugin/list').length, 0)
  assert.ok(!init(r).slash_commands.includes('linear'))
})

await check('Custom prompts listed, project wins, built-in name and bad file skipped', async () => {
  const dir = dirs('prompts', {
    userPrompts: { 'a.md': '---\ndescription: User A\nargument-hint: <x>\n---\nuser a', 'review.md': 'mine', 'broken.md': '---\nno end' },
    projectPrompts: { 'a.md': '---\ndescription: Project A\n---\nproject a $1' },
  })
  const r = await run('prompts', { dir })
  const i = init(r)
  assert.deepEqual(i.slash_commands, ['compact', 'review', 'a'])
  assert.deepEqual(i.slash_command_meta[2], { name: 'a', source: 'prompt', description: 'Project A' })
  assert.ok(warns(r).some((t) => t.includes('broken.md')), JSON.stringify(warns(r)))
})

await check('A prompt is expanded before turn/start; skills, unknown names and text go as typed', async () => {
  const dir = dirs('expand', { userPrompts: { 'a.md': '---\ndescription: A\n---\nDo $1 then $2.' } })
  const r = await run('expand', {
    dir,
    env: { PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': skillsReply }) },
    // /compact first: its reply names no turn and the items fixture reuses one
    // turn id, so after another turn its completion names a retired turn, never
    // ends, and stdin stays open (no group kill on Windows to end the run).
    prompts: ['/compact', '/a x y', '/unknown x', 'hello', '/tidy do it'],
  })
  assert.deepEqual(turnTexts(r), ['Do x then y.', '/unknown x', 'hello', '/tidy do it'])
  assert.equal(calls(r, 'thread/compact/start').length, 1)
})

await check('Claude arguments and a native skill both reach the first turns of a new session', async () => {
  const dir = dirs('claude-global', {
    userPrompts: { 'ship.md': '---\nargument-style: claude\n---\nShip $0 to $ARGUMENTS[1]; raw: $ARGUMENTS' },
  })
  const path = join(dir.home, 'skills', 'ship', 'SKILL.md')
  const skills = { data: [{ skills: [
    { name: 'ship', scope: 'user', enabled: true, path },
    { name: 'disabled', scope: 'user', enabled: false },
    { name: 'bundled', scope: 'system', enabled: true },
  ] }] }
  const options = { dir, env: { PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': skills }) } }
  const run1 = await run('claude-global', { ...options, prompts: ['/ship "release 42" production', '/skill:ship now'] })
  assert.deepEqual(turnTexts(run1), ['Ship release 42 to production; raw: "release 42" production', '$ship now'])
  assert.deepEqual(calls(run1, 'turn/start')[1].params.input[1], { type: 'skill', name: 'ship', path })
  assert.ok(init(run1).slash_commands.includes('skill:ship'))
  assert.ok(!init(run1).slash_commands.includes('disabled'))
  assert.ok(meta(init(run1)).includes('bundled:builtin'))
  writeFileSync(join(dir.home, 'prompts', 'ship.md'), '---\nargument-style: claude\n---\nEdited $0')
  const run2 = await run('edited-claude-global', { ...options, prompts: ['/ship staging'] })
  assert.deepEqual(turnTexts(run2).slice(-1), ['Edited staging'])
})

await check('Names slash.mjs answers with a notice: no prompt listed, a skill gets its prefix, /model starts no turn', async () => {
  const dir = dirs('notice-names', { userPrompts: { 'model.md': 'my model', 'usage.md': 'my usage', 'btw.md': 'my btw', 'status.md': 'my status', 'a.md': 'a' } })
  const path = join(dir.home, 'skills', 'effort', 'SKILL.md')
  const btwPath = join(dir.home, 'skills', 'btw', 'SKILL.md')
  const skills = { data: [{ skills: [
    { name: 'effort', scope: 'user', enabled: true, path },
    { name: 'btw', scope: 'user', enabled: true, path: btwPath },
  ] }] }
  const r = await run('notice-names', { dir, env: { PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': skills }) }, prompts: ['/model'] })
  const names = init(r).slash_commands
  assert.ok(names.includes('skill:effort') && names.includes('skill:btw') && names.includes('a'), JSON.stringify(names))
  for (const name of ['model', 'usage', 'effort', 'btw', 'status']) assert.ok(!names.includes(name), JSON.stringify(names))
  // The notice wins over the prompt of the same name.
  assert.equal(calls(r, 'turn/start').length, 0)
})

await check('Old codex (no list methods) and no prompt dirs: built-ins only, no error', async () => {
  const r = await run('caps-off', { env: { PUPPETEER_FIXTURE_UNKNOWN: 'skills/list,plugin/list' } })
  assert.deepEqual(init(r).slash_commands, ['compact', 'review'])
  assert.ok(!r.out.some((m) => m.type === '_puppeteer_error'))
  assert.deepEqual(warns(r).filter((t) => /list|prompt/.test(t)), [])
})

await check('A tool-less session lists nothing', async () => {
  const r = await run('no-tools', { env: { PUPPETEER_CODEX_NO_TOOLS: '1', PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': skillsReply }) } })
  assert.equal(calls(r, 'skills/list').length, 0)
  assert.equal(init(r).slash_commands, undefined)
})

await check('A slow skills/list never holds the init; the skills follow as an event', async () => {
  const r = await run('slow', {
    holdMs: 1500,
    env: { PUPPETEER_CODEX_RPC_TIMEOUT_SCALE: '0.1', PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': { delay: 600, reply: skillsReply } }) },
  })
  const i = init(r)
  assert.deepEqual(i.slash_commands, ['compact', 'review'])
  const [late] = listEvents(r)
  assert.ok(late && late.at > i.at, 'no later list event')
  assert.deepEqual(late.slash_commands, ['compact', 'review', 'tidy', 'ship'])
})

await check('A hanging skills/list: init goes out, then the timeout warning and the built-ins', async () => {
  const r = await run('hang', {
    holdMs: 1800,
    env: { PUPPETEER_CODEX_RPC_TIMEOUT_SCALE: '0.1', PUPPETEER_FIXTURE_LISTS: JSON.stringify({ 'skills/list': 'hang' }) },
  })
  assert.ok(init(r), 'no init')
  assert.ok(r.out.some((m) => m.type === '_puppeteer_ready'))
  assert.ok(warns(r).some((t) => /skills\/list/.test(t)), JSON.stringify(warns(r)))
  assert.deepEqual(listEvents(r).map((e) => e.slash_commands), [['compact', 'review']])
})

await check('slash_refresh re-reads the lists; a failed refresh keeps the cached list', async () => {
  const dir = dirs('refresh')
  const listsFile = join(dir.work, 'lists.json')
  const one = { data: [{ skills: [{ name: 'tidy', scope: 'user' }] }] }
  const two = { data: [{ skills: [{ name: 'tidy', scope: 'user' }, { name: 'ship', scope: 'repo' }] }] }
  // Swapped whole, so the fixture never reads a half-written file.
  const setLists = (lists) => { writeFileSync(`${listsFile}.tmp`, JSON.stringify(lists)); renameSync(`${listsFile}.tmp`, listsFile) }
  setLists({ 'skills/list': one })
  let step = 0
  const r = await run('refresh', {
    dir,
    env: { PUPPETEER_FIXTURE_LISTS_FILE: listsFile },
    onMessage: (msg, { send, close }) => {
      if (msg.type === '_puppeteer_ready') {
        setLists({ 'skills/list': two })
        send({ type: 'slash_refresh' })
      } else if (msg.type === 'system' && msg.subtype === 'slash_commands' && ++step === 1) {
        setLists({ 'skills/list': { error: { code: -1, message: 'boom' } } })
        send({ type: 'slash_refresh' })
      } else if (msg.type === 'system' && msg.subtype === 'slash_commands') close()
    },
  })
  assert.deepEqual(init(r).slash_commands, ['compact', 'review', 'tidy'])
  assert.deepEqual(listEvents(r).map((e) => e.slash_commands), [['compact', 'review', 'tidy', 'ship'], ['compact', 'review', 'tidy', 'ship']])
  assert.ok(warns(r).some((t) => /skills\/list/.test(t)))
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ checks, pass }))
process.exit(pass ? 0 : 1)
