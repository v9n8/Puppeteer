// Slash commands on Codex (slash.mjs): `/compact` runs thread/compact/start and
// `/review` runs review/start instead of reaching the model as text, each shown
// as a normal finished turn; `/init`, `/clear`, `/usage`, `/model`, `/effort`
// and a call this codex does not know end with a notice and no turn. Anything else that only looks like a
// command, and every prompt of a tool-less session, is a plain turn/start.
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))
const T = 'fixture-thread'
const turnId = 'fixture-turn'
const note = (method, params) => ({ method, params: { threadId: T, turnId, ...params } })
const turnStarted = { method: 'turn/started', params: { threadId: T, turn: { id: turnId } } }
const compaction = { id: 'x1', type: 'contextCompaction' }
const compactScript = [turnStarted, note('item/started', { item: compaction }), note('item/completed', { item: compaction }), note('thread/compacted', {})]

const baseEnv = { ...process.env }
for (const k of [
  'PUPPETEER_RESUME_SESSION', 'PUPPETEER_FORK_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS',
  'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_STYLE', 'PUPPETEER_CODEX_MCP',
  'PUPPETEER_CODEX_NO_TOOLS', 'PUPPETEER_CODEX_VERSION', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC',
  'PUPPETEER_FIXTURE_SLASH', 'PUPPETEER_FIXTURE_UNKNOWN', 'PUPPETEER_FIXTURE_REFUSE',
]) delete baseEnv[k]

// Every sidecar runs in a process group of its own, so the fixture app-server
// under it is killed too when a run hangs (a red run must leave nothing behind).
const groups = new Set()
process.on('exit', () => { for (const pid of groups) try { process.kill(-pid, 'SIGKILL') } catch {} })

// A prompt: its text, or { text, images }.
const prompt = (p) => ({ type: 'prompt', ...(typeof p === 'string' ? { text: p } : p) })

// Runs the sidecar with `prompts` sent once it is ready; stdin closes once each
// prompt ended (a result or a turn that never started), or right away with
// `closeEarly`. `onMessage(msg, child)` sees every stdout message.
function run(name, { env = {}, prompts, closeEarly = false, onMessage } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-slash-${name}-`))
  const log = join(work, 'fixture.log')
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      detached: true,
      env: {
        ...baseEnv,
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
        out.push(msg)
        onMessage?.(msg, { send })
        if (msg.type === '_puppeteer_ready' && !closeEarly) for (const p of prompts) send(prompt(p))
        if ((msg.type === 'result' || msg.type === '_puppeteer_turn_failed') && ++ended === prompts.length) setTimeout(close, 200)
      }
    })
    child.stderr.on('data', () => {})
    if (closeEarly) {
      for (const p of prompts) send(prompt(p))
      close()
    }
    const timer = setTimeout(() => { try { process.kill(-child.pid, 'SIGKILL') } catch {} }, 8_000)
    child.on('exit', (code, signal) => {
      clearTimeout(timer)
      // The fixture exits on its own once its stdin closes; this is the backstop.
      try { process.kill(-child.pid, 'SIGKILL') } catch {}
      groups.delete(child.pid)
      const requests = existsSync(log)
        ? readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)).filter((e) => e.method)
        : []
      resolve({ out, requests, code, signal })
    })
  })
}

const calls = (r, method) => r.requests.filter((e) => e.method === method)
const turnTexts = (r) => calls(r, 'turn/start').map((e) => e.params.input?.[0]?.text)
const logs = (r, level) => r.out.filter((m) => m.type === '_puppeteer_log' && m.level === level).map((m) => m.text)
const types = (r) => r.out.map((m) => m.type === 'system' ? `system ${m.subtype}${m.status ? ` ${m.status}` : ''}` : m.type)
const assistantTexts = (r) => r.out.filter((m) => m.type === 'assistant').flatMap((m) => m.message.content.filter((b) => b.type === 'text').map((b) => ({ text: b.text, phase: m.message.phase })))
const noTurnCalls = (r) => {
  for (const m of ['turn/start', 'thread/compact/start', 'review/start']) assert.equal(calls(r, m).length, 0, `${m} was called`)
}

const checks = {}
async function check(name, fn) {
  try { await fn(); checks[name] = true } catch (e) { checks[name] = false; console.error(`${name}: ${e.message}`) }
}

await check('A compact calls thread/compact/start, not turn/start', async () => {
  const r = await run('a', { prompts: ['/compact'], env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': compactScript }) } })
  const compact = calls(r, 'thread/compact/start')
  assert.equal(compact.length, 1)
  assert.deepEqual(compact[0].params, { threadId: T })
  assert.equal(calls(r, 'turn/start').length, 0)
  assert.ok(!r.requests.some((e) => JSON.stringify(e.params ?? null).includes('/compact')), 'a request carried "/compact"')
  const seen = types(r)
  const status = seen.indexOf('system status compacting')
  const boundary = seen.indexOf('system compact_boundary')
  const result = seen.indexOf('result')
  assert.ok(status >= 0 && status < boundary, seen.join(','))
  assert.equal(seen.filter((t) => t === 'system compact_boundary').length, 1)
  assert.ok(boundary < result && seen[result + 1] === '_puppeteer_done', seen.join(','))
  assert.equal(r.out.find((m) => m.type === 'result').subtype, 'success')
})

await check('A2 compact drops its instructions with a note', async () => {
  const r = await run('a2', { prompts: ['/compact keep the API notes'], env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': compactScript }) } })
  const compact = calls(r, 'thread/compact/start')
  assert.equal(compact.length, 1)
  assert.deepEqual(compact[0].params, { threadId: T })
  assert.equal(calls(r, 'turn/start').length, 0)
  assert.ok(logs(r, 'info').some((t) => /\/compact/.test(t) && /not used/.test(t)), JSON.stringify(logs(r, 'info')))
})

await check('A3 a compact does not take the framing seed', async () => {
  const r = await run('a3', {
    prompts: ['/compact', 'hello'],
    env: { PUPPETEER_RESUME_SESSION: T, PUPPETEER_CODEX_SEED_FRAMING: 'SEED-A3', PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': compactScript }) },
  })
  const order = r.requests.map((e) => e.method).filter((m) => m === 'thread/compact/start' || m === 'turn/start')
  assert.deepEqual(order, ['thread/compact/start', 'turn/start'])
  assert.ok(turnTexts(r)[0]?.startsWith('SEED-A3'), JSON.stringify(turnTexts(r)))
  assert.ok(turnTexts(r)[0]?.endsWith('hello'))
  const seen = types(r)
  assert.equal(seen.filter((t) => t === '_puppeteer_framing_seeded').length, 1)
  assert.ok(seen.indexOf('_puppeteer_framing_seeded') > seen.indexOf('result'), seen.join(','))
})

await check('A4 Stop during a compaction interrupts its turn', async () => {
  let asked = false
  const r = await run('a4', {
    prompts: ['/compact'],
    env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': [turnStarted, note('item/started', { item: compaction }), { hold: true }] }) },
    // After turn/started, which comes with the item/started that sends a second status.
    onMessage: (m, { send }) => {
      if (asked || m.type !== 'system' || m.status !== 'compacting') return
      asked = true
      setTimeout(() => send({ type: 'interrupt' }), 300)
    },
  })
  const interrupts = calls(r, 'turn/interrupt')
  assert.equal(interrupts.length, 1)
  assert.deepEqual(interrupts[0].params, { threadId: T, turnId })
  assert.equal(r.out.find((m) => m.type === 'result')?.subtype, 'interrupted')
})

const reviewScript = [
  turnStarted,
  note('item/started', { item: { id: 'v1', type: 'enteredReviewMode', review: 'current changes' } }),
  note('item/completed', { item: { id: 'v1', type: 'enteredReviewMode', review: 'current changes' } }),
  note('item/completed', { item: { id: 'v2', type: 'exitedReviewMode', review: 'No issues found.' } }),
]

await check('B review calls review/start on the uncommitted changes', async () => {
  const r = await run('b', { prompts: ['/review'], env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'review/start': reviewScript }) } })
  const review = calls(r, 'review/start')
  assert.equal(review.length, 1)
  assert.deepEqual(review[0].params, { threadId: T, target: { type: 'uncommittedChanges' } })
  assert.equal(calls(r, 'turn/start').length, 0)
  assert.deepEqual(assistantTexts(r), [{ text: 'No issues found.', phase: 'final_answer' }])
  assert.equal(r.out.find((m) => m.type === 'result')?.subtype, 'success')
})

await check('B2 review with text is a custom review', async () => {
  const r = await run('b2', { prompts: ['/review focus on auth'], env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'review/start': reviewScript }) } })
  const review = calls(r, 'review/start')
  assert.equal(review.length, 1)
  assert.deepEqual(review[0].params, { threadId: T, target: { type: 'custom', instructions: 'focus on auth' } })
  assert.equal(calls(r, 'turn/start').length, 0)
})

for (const cmd of ['init', 'clear', 'usage', 'model', 'effort', 'btw']) {
  await check(`C /${cmd} has no Codex call: a notice, no turn`, async () => {
    // /clear also closes stdin at once: a session that ends on a notice ends well.
    const r = await run(`c-${cmd}`, { prompts: [`/${cmd}`], closeEarly: cmd === 'clear' })
    noTurnCalls(r)
    assert.ok(logs(r, 'warn').some((t) => t.includes(`/${cmd}`)), JSON.stringify(logs(r, 'warn')))
    const seen = types(r)
    assert.equal(seen.filter((t) => t === '_puppeteer_turn_failed').length, 1, seen.join(','))
    assert.ok(!seen.includes('_puppeteer_error') && !seen.includes('result'), seen.join(','))
    assert.equal(r.code, 0)
  })
}

await check('D a codex without thread/compact/start: tried, then a notice', async () => {
  const r = await run('d', { prompts: ['/compact'], env: { PUPPETEER_FIXTURE_UNKNOWN: 'thread/compact/start' } })
  assert.equal(calls(r, 'thread/compact/start').length, 1)
  assert.equal(calls(r, 'turn/start').length, 0)
  assert.ok(logs(r, 'warn').some((t) => t.includes('thread/compact/start') && t.includes('/compact')), JSON.stringify(logs(r, 'warn')))
  const seen = types(r)
  assert.equal(seen.filter((t) => t === '_puppeteer_turn_failed').length, 1, seen.join(','))
  assert.ok(!seen.includes('_puppeteer_error') && !seen.includes('result') && !seen.includes('system status compacting'), seen.join(','))
})

await check('D2 a compact refused for another reason is an error naming the call', async () => {
  const r = await run('d2', { prompts: ['/compact'], env: { PUPPETEER_FIXTURE_REFUSE: 'thread/compact/start' } })
  assert.equal(calls(r, 'thread/compact/start').length, 1)
  assert.equal(calls(r, 'turn/start').length, 0)
  const errors = r.out.filter((m) => m.type === '_puppeteer_error').map((m) => m.error)
  assert.equal(errors.length, 1, JSON.stringify(errors))
  assert.match(errors[0], /^thread\/compact\/start failed: /)
  const seen = types(r)
  assert.equal(seen.filter((t) => t === '_puppeteer_turn_failed').length, 1, seen.join(','))
  assert.ok(!seen.includes('result') && !seen.includes('system status compacting'), seen.join(','))
})

await check('E only the exact command word is a command', async () => {
  const r = await run('e', { prompts: ['/compactor x', 'please /compact', '/Compact'] })
  assert.deepEqual(turnTexts(r), ['/compactor x', 'please /compact', '/Compact'])
  assert.equal(calls(r, 'thread/compact/start').length, 0)
})

await check('F a tool-less session never runs a command', async () => {
  const r = await run('f', { prompts: ['/review'], env: { PUPPETEER_CODEX_NO_TOOLS: '1' } })
  assert.deepEqual(turnTexts(r), ['/review'])
  assert.equal(calls(r, 'review/start').length, 0)
})

// A codex that does not keep the permission mode on the thread (below 0.133,
// so the mode goes on every turn/start): review/start could not carry it, and
// the reviewer runs commands. A compaction runs none, so it still goes.
await check('G no /review where the permission mode goes on every turn; /compact still goes', async () => {
  const r = await run('g-review', { prompts: ['/review'], env: { PUPPETEER_CODEX_VERSION: '0.132.0', PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'review/start': reviewScript }) } })
  noTurnCalls(r)
  assert.ok(logs(r, 'warn').some((t) => t.includes('/review')), JSON.stringify(logs(r, 'warn')))
  const seen = types(r)
  assert.equal(seen.filter((t) => t === '_puppeteer_turn_failed').length, 1, seen.join(','))
  assert.ok(!seen.includes('_puppeteer_error') && !seen.includes('result'), seen.join(','))
  const c = await run('g-compact', { prompts: ['/compact'], env: { PUPPETEER_CODEX_VERSION: '0.132.0', PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': compactScript }) } })
  assert.equal(calls(c, 'thread/compact/start').length, 1)
  assert.equal(c.out.find((m) => m.type === 'result')?.subtype, 'success')
})

await check('H images sent with a command are dropped with a note', async () => {
  const image = { media_type: 'image/png', data: 'iVBORw0KGgo=' }
  const r = await run('h', { prompts: [{ text: '/compact', images: [image] }], env: { PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': compactScript }) } })
  assert.deepEqual(calls(r, 'thread/compact/start')[0]?.params, { threadId: T })
  assert.ok(logs(r, 'info').some((t) => /image/i.test(t) && t.includes('/compact')), JSON.stringify(logs(r, 'info')))
})

// The prompt's mode reaches review/start only through the thread: a mode the
// thread does not hold yet refuses the review instead of running it under the old one.
await check('I a /review with a mode the thread does not hold: a notice, no review', async () => {
  const r = await run('i', { prompts: [{ text: '/review', mode: 'default' }], env: { PUPPETEER_PERMISSION_MODE: 'bypassPermissions', PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'review/start': reviewScript }) } })
  noTurnCalls(r)
  assert.ok(logs(r, 'warn').some((t) => t.includes('/review')), JSON.stringify(logs(r, 'warn')))
  const seen = types(r)
  assert.equal(seen.filter((t) => t === '_puppeteer_turn_failed').length, 1, seen.join(','))
  assert.ok(!seen.includes('_puppeteer_error') && !seen.includes('result') && !seen.includes('_puppeteer_mode_changed'), seen.join(','))
})

await check('I2 a /review with the mode in force runs', async () => {
  const r = await run('i2', { prompts: [{ text: '/review', mode: 'bypassPermissions' }], env: { PUPPETEER_PERMISSION_MODE: 'bypassPermissions', PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'review/start': reviewScript }) } })
  const review = calls(r, 'review/start')
  assert.equal(review.length, 1)
  assert.deepEqual(review[0].params, { threadId: T, target: { type: 'uncommittedChanges' } })
  assert.equal(r.out.find((m) => m.type === 'result')?.subtype, 'success')
})

await check('R reviewModeNotice', async () => {
  const { reviewModeNotice } = await import(pathToFileURL(join(here, 'slash.mjs')).href)
  const review = { name: 'review', method: 'review/start', params: { threadId: 't', target: { type: 'uncommittedChanges' } } }
  const compact = { name: 'compact', method: 'thread/compact/start', params: { threadId: 't' } }
  for (const [mode, current] of [['default', 'bypassPermissions'], ['default', null], [undefined, null]]) {
    assert.match(reviewModeNotice(review, mode, current) ?? '', /\/review was not started/, `${mode} under ${current}`)
  }
  for (const [mode, current] of [['bypassPermissions', 'bypassPermissions'], [undefined, 'default'], ['bogus', 'default']]) {
    assert.equal(reviewModeNotice(review, mode, current), null, `${mode} under ${current}`)
  }
  for (const call of [compact, { notice: 'x' }, null]) assert.equal(reviewModeNotice(call, 'default', 'bypassPermissions'), null, JSON.stringify(call))
})

await check('U slashCall and shownItem', async () => {
  const { slashCall, shownItem, steerNotice } = await import(pathToFileURL(join(here, 'slash.mjs')).href)
  const caps = { 'thread/compact/start': true }
  const missing = slashCall('/compact', 't', { 'thread/compact/start': false })
  assert.ok(missing.notice && !missing.method && missing.notice.includes('thread/compact/start'), JSON.stringify(missing))
  assert.deepEqual(slashCall('/review', 't', {}), { name: 'review', method: 'review/start', params: { threadId: 't', target: { type: 'uncommittedChanges' } } })
  assert.deepEqual(slashCall('  /compact  ', 't', {}), { name: 'compact', method: 'thread/compact/start', params: { threadId: 't' } })
  for (const text of ['/compactor', '/review-pr', '/usr/bin/x', 'please /compact', '/Compact', '', null]) assert.equal(slashCall(text, 't', {}), null, String(text))
  assert.ok(slashCall('/init', 't', {}).notice)
  // Model and effort are set in Puppeteer's model picker, sent with every turn/start.
  const runOptions = (name) => ({ notice: `⚠ Change the ${name} in Puppeteer's model picker: /${name} was not sent to the model.` })
  assert.deepEqual(slashCall('/model', 't', {}), runOptions('model'))
  assert.deepEqual(slashCall('/model gpt-x', 't', {}), runOptions('model'))
  assert.deepEqual(slashCall('/effort high', 't', {}), runOptions('effort'))
  assert.deepEqual(slashCall('/usage', 't', {}), { notice: '⚠ Codex has no /usage: nothing was sent to the model.' })
  for (const text of ['/modelx', 'tell me /model', '/Model', '/usages']) assert.equal(slashCall(text, 't', {}), null, text)
  // Claude commands Codex has no call for: a notice, no model turn.
  for (const name of ['status', 'diff', 'mcp', 'help', 'new']) {
    const notice = { notice: `⚠ Codex has no /${name}: nothing was sent to the model.` }
    assert.deepEqual(slashCall(`/${name}`, 't', {}), notice, name)
    assert.deepEqual(slashCall(`/${name} now`, 't', {}), notice, name)
  }
  assert.deepEqual(slashCall('/init', 't', {}), { notice: '⚠ Codex has no /init: nothing was sent to the model.' })
  for (const text of ['/statusx', '/Status', '/helpme', '/news']) assert.equal(slashCall(text, 't', {}), null, text)
  // /btw is Puppeteer's side chat, answered in the desktop composer: here (the Controller, a steer) only a notice.
  const sideChat = { notice: '⚠ /btw opens the Side chat in Puppeteer\'s desktop composer: nothing was sent to the model.' }
  assert.deepEqual(slashCall('/btw', 't', {}), sideChat)
  assert.deepEqual(slashCall('/btw why is CI red?', 't', caps), sideChat)
  assert.equal(steerNotice('/btw why?'), sideChat.notice)
  assert.equal(steerNotice('/model gpt-x'), runOptions('model').notice)
  // /compact and /review start a turn of their own: a steer refuses them, naming the command.
  for (const [text, name] of [['/compact', 'compact'], ['/compact keep tests', 'compact'], ['/review', 'review'], ['/review x', 'review']]) {
    assert.match(steerNotice(text) ?? '', new RegExp(`/${name} cannot run inside a turn: send it again as a message`), text)
  }
  for (const text of ['please /compact', '/Compact', '/compactor', '/review-pr', 'hello']) assert.equal(steerNotice(text), null, text)
  for (const text of ['/btwx', '/BTW', 'hỏi /btw']) assert.equal(slashCall(text, 't', {}), null, text)
  assert.ok(slashCall('/review x', 't', {}, true).notice)
  assert.equal(slashCall('/compact', 't', {}, true).method, 'thread/compact/start')
  assert.deepEqual(shownItem({ id: 'v2', type: 'exitedReviewMode', review: 'Fine.' }), { id: 'v2', type: 'agentMessage', text: 'Fine.', phase: 'final_answer' })
  const other = { id: 'v1', type: 'enteredReviewMode', review: 'x' }
  assert.equal(shownItem(other), other)
  assert.equal(shownItem(null), null)
})

const pass = Object.values(checks).every(Boolean)
console.log(JSON.stringify({ checks, pass }))
process.exit(pass ? 0 : 1)
