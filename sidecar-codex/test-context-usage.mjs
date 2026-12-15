// Exercise the ordered context stream independently of cumulative turn usage.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

// Each prompt in `prompts` is sent once the session is ready; resolves on exit.
// `model` is the one every context record must carry.
function runSidecar(name, script, { resume = false, fork = false, prompts = 1, slash = false, env = {}, model = script.model || 'fixture' } = {}) {
  const work = mkdtempSync(join(tmpdir(), `puppeteer-codex-context-${name}-`))
  const childEnv = { ...process.env }
  for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_KEEP_OPEN', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_LOG']) delete childEnv[k]
  return new Promise((resolve) => {
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...childEnv,
        PUPPETEER_PERMISSION_MODE: 'default',
        PUPPETEER_CODEX_PATH: fixture,
        ...(slash ? {
          PUPPETEER_FIXTURE_ITEMS: '[]',
          PUPPETEER_FIXTURE_SLASH: JSON.stringify({ 'thread/compact/start': script }),
        } : { PUPPETEER_FIXTURE_USAGE: JSON.stringify(script) }),
        ...(fork ? { PUPPETEER_RESUME_SESSION: 'parent', PUPPETEER_FORK_SESSION: '1' } : {}),
        ...(resume ? { PUPPETEER_RESUME_SESSION: 'fixture-thread' } : {}),
        ...env,
      },
    })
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
        if (msg.type === '_puppeteer_ready') {
          for (let i = 0; i < prompts; i++) child.stdin.write(JSON.stringify({ type: 'prompt', text: slash ? '/compact' : `p${i}` }) + '\n')
        }
      }
    })
    // A hang fails the test instead of blocking CI.
    const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 8000)
    child.on('close', (code) => {
      clearTimeout(timer)
      assert.equal(code, 0, name)
      const init = out.find((m) => m.subtype === 'init')
      assert.ok(init.contextStreamId)
      const events = out.filter((m) => m.type === '_puppeteer_context_usage' || m.subtype === 'compact_boundary')
      for (const [i, m] of events.entries()) {
        assert.equal(m.seq, i + 1)
        assert.equal(m.streamId ?? m.contextStreamId, init.contextStreamId)
        assert.equal(m.threadId, 'fixture-thread')
        if (m.phase) assert.equal(m.model, model)
      }
      resolve({
        stream: init.contextStreamId,
        init,
        results: out.filter((m) => m.type === 'result'),
        errors: out.filter((m) => m.type === '_puppeteer_error' || m.type === '_puppeteer_turn_failed').map((m) => m.error ?? m.type),
        order: out.flatMap((m) => m.type === 'result' ? ['result'] : events.includes(m)
          ? [[m.turnId, m.phase ?? m.subtype, m.totalTokens, m.maxTokens]] : []),
      })
    })
  })
}

const scope = (id) => [id, 'scope', null, null]
const sample = (id, count, limit = null) => [id, 'sample', count, limit]
const t = 'turn-0'
const multi = await runSidecar('multi', { turns: [{ updates: [
  { last: { inputTokens: 1000, cachedInputTokens: 800, outputTokens: 50, reasoningOutputTokens: 10 }, modelContextWindow: 258400 },
  { last: { input_tokens: 1700, cached_input_tokens: 1500, output_tokens: 80, reasoning_output_tokens: 30 } },
] }] })
assert.deepEqual(multi.order, [scope(t), sample(t, 1050, 258400), sample(t, 1780), 'result'])
assert.equal(multi.init.model, 'fixture')
assert.equal(multi.results[0].model, 'fixture')
const sequence = await runSidecar('sequence', { turns: [
  { updates: [{ last: { inputTokens: 1 } }] }, { fail: true }, {}, { noTurnId: true, updates: [{ output_tokens: 7 }] },
] }, { prompts: 4 })
assert.deepEqual(sequence.order, [scope(t), sample(t, 1), 'result', scope('turn-2'), 'result', scope('turn-3'), sample('turn-3', 7), 'result'])
assert.notEqual(sequence.stream, multi.stream)

for (const [count, cumulative] of [[112660, 1281731], [92238, 861731]]) {
  const sol = await runSidecar('sol', { model: 'gpt-6.2-sol', turns: [{ updates: [{
    total: { inputTokens: cumulative - 31, cachedInputTokens: 100, outputTokens: 31 },
    last: { totalTokens: count, inputTokens: 100, outputTokens: 31 }, modelContextWindow: 475000,
  }] }] })
  assert.deepEqual(sol.order, [scope(t), sample(t, count, 475000), 'result'])
  assert.deepEqual(sol.results[0].usage, {
    input_tokens: cumulative - 131, output_tokens: 31, cache_creation_input_tokens: 0, cache_read_input_tokens: 100,
  })
}
const invalid = [null, '123', -1, 0, 1.5, Number.MAX_SAFE_INTEGER + 1, true]
const partial = await runSidecar('partial', { turns: [{ updates: [
  { total: { totalTokens: 1000 } }, { total_token_usage: { input_tokens: 1000 } },
  { last: { inputTokens: -2, outputTokens: 10 } }, { last: { inputTokens: Number.MAX_SAFE_INTEGER, outputTokens: 1 } },
  ...invalid.map((totalTokens) => ({ last: { totalTokens, inputTokens: 99 }, modelContextWindow: totalTokens })),
  { last: { totalTokens: 0, inputTokens: 99 }, modelContextWindow: 10 },
  { last_token_usage: { total_tokens: 13, input_tokens: 1 }, model_context_window: -1 },
] }] })
assert.deepEqual(partial.order, [scope(t), sample(t, null, 10), sample(t, 13), 'result'])

const threadId = 'fixture-thread'
const event = (method, params) => ({ method, params: { threadId, turnId: t, ...params } })
// The meter reads a snake-case envelope; turn accounting reads what it read before,
// so the thread's total_token_usage never becomes this turn's usage.
const snake = await runSidecar('snake', { turns: [{ events: [{ method: 'thread/tokenUsage/updated', params: {
  thread_id: threadId, turn_id: t, token_usage: { total_token_usage: { input_tokens: 5000, output_tokens: 100 },
    last_token_usage: { total_tokens: 700, input_tokens: 600, output_tokens: 100 }, model_context_window: 475000 } } }] }] })
assert.deepEqual(snake.order, [scope(t), sample(t, 700, 475000), 'result'])
assert.equal(snake.results[0].usage, undefined)
const bogus = { last: { totalTokens: 999 }, modelContextWindow: 999 }
const replay = await runSidecar('resume', {
  replay: { inputTokens: 10000 }, replayWindow: 999, replayLate: true,
  turns: [{
    before: [
      event('turn/started', { threadId: 'foreign', turn: { id: 'other' } }),
      event('thread/tokenUsage/updated', { turnId: 'old', tokenUsage: bogus }),
    ],
    immediate: true, skipStarted: true, events: [
      event('turn/started', { turn: { id: 'old' } }),
      event('turn/completed', { threadId: 'foreign', turn: { id: t } }),
      event('turn/completed', { turn: { id: 'old' } }),
      event('thread/tokenUsage/updated', { turnId: 'old', tokenUsage: { modelContextWindow: 999 } }),
      event('thread/tokenUsage/updated', { threadId: 'foreign', tokenUsage: bogus }),
      event('thread/tokenUsage/updated', { model: 'other', tokenUsage: bogus }),
      event('thread/tokenUsage/updated', { tokenUsage: { ...bogus, model: 'other' } }),
      event('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 42 } } }),
    ],
  }, {
    before: [event('turn/started', { turn: { id: t } }), event('turn/completed', { turn: { id: t } })],
    updates: [{ last: { totalTokens: 43 } }],
  }],
}, { prompts: 2, resume: true })
assert.deepEqual(replay.order, [scope(t), sample(t, 42), 'result', scope('turn-1'), sample('turn-1', 43), 'result'])
const fork = await runSidecar('fork', { turns: [{ events: [
  event('thread/tokenUsage/updated', { threadId: 'parent', tokenUsage: bogus }),
] }] }, { fork: true })
assert.deepEqual(fork.order, [scope(t), 'result'])

const item = { type: 'contextCompaction', id: 'compact' }
const boundary = [t, 'compact_boundary', undefined, undefined]
const compact = await runSidecar('compact', { turns: [{ events: [
  event('item/completed', { threadId: 'other', item }),
  event('thread/compacted', { turnId: 'previous' }),
  event('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 112660 }, modelContextWindow: 475000 } }),
  event('item/started', { item }),
  { method: 'thread/tokenUsage/updated', params: { thread_id: threadId, turn_id: t,
    token_usage: { last_token_usage: { total_tokens: 25701, input_tokens: 0, output_tokens: 0 }, model_context_window: 475000 } } },
  event('item/completed', { item }), event('thread/compacted'),
  event('item/started', { item: { ...item, id: 'second' } }),
  event('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 0 }, modelContextWindow: 475000 } }),
] }] })
assert.deepEqual(compact.order, [scope(t), sample(t, 112660, 475000), boundary, sample(t, 25701, 475000), boundary, sample(t, null, 475000), 'result'])
const legacy = await runSidecar('legacy', { turns: [{ idless: true, skipStarted: true,
  updates: [{ last: { totalTokens: 31 } }] }] })
assert.deepEqual(legacy.order, [scope(null), sample(null, 31), 'result'])
// A codex whose reply names no turn: only its own completion confirms a stale
// compaction bound before the reply. Unlike /compact, a turn/start did not
// compact the thread, so a completion naming another turn releases no boundary.
const legacyStale = await runSidecar('legacy-stale-compaction', { turns: [{ idless: true, skipCompleted: true,
  before: [event('turn/started', { turn: { id: 'old' } }), event('item/started', { turnId: 'old', item })],
  events: [event('turn/completed', { turn: { id: t } })] }] })
assert.deepEqual(legacyStale.order, [scope('old'), 'result'])
const slash = await runSidecar('slash', [
  event('thread/compacted', { turnId: 'fixture-turn' }),
  event('thread/tokenUsage/updated', { turnId: 'fixture-turn', tokenUsage: { last: { totalTokens: 25701 } } }),
], { slash: true })
assert.deepEqual(slash.order, [scope('fixture-turn'), ['fixture-turn', 'compact_boundary', undefined, undefined],
  sample('fixture-turn', 25701), 'result'])
// A /compact turn is never named to turn accounting (its reply is {} and no
// turn/started comes), so its usage updates only move the baseline: no usage
// on its result, and none of them counts toward PUPPETEER_MAX_TURNS.
const rpcLog = join(mkdtempSync(join(tmpdir(), 'puppeteer-codex-context-log-')), 'rpc.jsonl')
const compactItem = { type: 'contextCompaction', id: 'c', turnId: 'fixture-turn' }
const slashUsage = await runSidecar('slash-usage', [
  event('item/started', { turnId: 'fixture-turn', item: compactItem }),
  event('thread/tokenUsage/updated', { turnId: 'fixture-turn', tokenUsage: {
    total: { inputTokens: 5000, outputTokens: 100 }, last: { inputTokens: 400, outputTokens: 20 } } }),
  { wait: 100 },
  event('item/completed', { turnId: 'fixture-turn', item: compactItem }),
], { slash: true, env: { PUPPETEER_MAX_TURNS: '1', PUPPETEER_FIXTURE_LOG: rpcLog } })
assert.equal(slashUsage.results.length, 1)
assert.equal(slashUsage.results[0].usage, undefined)
assert.ok(!readFileSync(rpcLog, 'utf8').includes('"turn/interrupt"'))

// An own-thread turn/completed ends the turn however far the meter got: after an
// id-less update bound the /compact turn without its id, and before the
// turn/start reply or any turn/started.
const unnamed = await runSidecar('slash-unnamed', [
  { method: 'thread/tokenUsage/updated', params: { threadId, tokenUsage: { last: { totalTokens: 31 } } } },
], { slash: true })
assert.deepEqual(unnamed.order, [scope(null), sample(null, 31), scope('fixture-turn'), 'result'])
const early = await runSidecar('early-completion', { turns: [{
  before: [event('turn/completed', { turn: { id: t } })], skipStarted: true, skipCompleted: true,
  updates: [{ last: { totalTokens: 5 } }],
}] })
assert.deepEqual(early.order, ['result'])
// A stale own-thread turn/started before the reply: the reply's turn is the one
// measured and ended, and the stale turn's completion no longer ends it.
const staleStart = await runSidecar('stale-start', { turns: [{
  before: [event('turn/started', { turn: { id: 'old' } })],
  events: [event('turn/completed', { turn: { id: 'old' } })],
  updates: [{ last: { totalTokens: 44 } }],
}] }, { resume: true })
assert.deepEqual(staleStart.order, [scope('old'), scope(t), sample(t, 44), 'result'])
// A /compact reply names no turn, so a stale thread/compacted can bind the meter;
// the turn's own completion still ends it.
const staleCompact = await runSidecar('slash-stale', [
  event('thread/compacted', { turnId: 'old' }),
  event('thread/compacted', { turnId: 'fixture-turn' }),
], { slash: true })
assert.equal(staleCompact.results.length, 1)
// Until the reply or the turn's own completion confirms a turn bound before it,
// that turn's readings wait: a stale turn's never show, an own turn's do.
const staleUsage = await runSidecar('stale-start-usage', { turns: [{
  before: [event('turn/started', { turn: { id: 'old' } }),
    event('thread/tokenUsage/updated', { turnId: 'old', tokenUsage: { last: { totalTokens: 777 } } })],
  updates: [{ last: { totalTokens: 44 } }],
}] }, { resume: true })
assert.deepEqual(staleUsage.order, [scope('old'), scope(t), sample(t, 44), 'result'])
const ownEarly = await runSidecar('own-start-usage', { turns: [{
  before: [event('turn/started', { turn: { id: t } }), event('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 33 } } })],
  updates: [{ last: { totalTokens: 44 } }],
}] })
assert.deepEqual(ownEarly.order, [scope(t), sample(t, 33), sample(t, 44), 'result'])
// The /compact turn's own completion names another turn than the stale
// thread/compacted bound, so that binding's readings are dropped. The thread
// did compact, so its boundary stays: the meter re-measures, never shows 99999.
const staleCompactUsage = await runSidecar('slash-stale-usage', [
  event('thread/compacted', { turnId: 'old' }),
  event('thread/tokenUsage/updated', { turnId: 'old', tokenUsage: { last: { totalTokens: 99999 } } }),
  event('thread/compacted', { turnId: 'fixture-turn' }),
  event('thread/tokenUsage/updated', { turnId: 'fixture-turn', tokenUsage: { last: { totalTokens: 25701 } } }),
], { slash: true })
assert.deepEqual(staleCompactUsage.order, [scope('old'), ['old', 'compact_boundary', undefined, undefined],
  'result'])
// Before the reply, a completion naming another turn than turn/started bound
// may be ours (the bound turn stale) or a stale one: it waits for the reply.
// The reply names the bound turn: the completion was stale, the turn goes on.
const foreignEnd = await runSidecar('foreign-completion', { turns: [{
  immediate: true, before: [event('turn/started', { turn: { id: t } }),
    event('thread/tokenUsage/updated', { tokenUsage: { last: { totalTokens: 33 } } }),
    event('turn/completed', { turn: { id: 'old' } })],
  updates: [{ last: { totalTokens: 44 } }],
}] })
assert.deepEqual(foreignEnd.order, [scope(t), sample(t, 33), sample(t, 44), 'result'])
// The reply names the completed turn: the binding was stale, the turn is over.
const heldEnd = await runSidecar('held-completion', { turns: [{
  immediate: true, skipCompleted: true, before: [event('turn/started', { turn: { id: 'old' } }),
    event('thread/tokenUsage/updated', { turnId: 'old', tokenUsage: { last: { totalTokens: 777 } } }),
    event('turn/completed', { turn: { id: t } })],
  updates: [{ last: { totalTokens: 44 } }],
}] }, { resume: true })
assert.deepEqual(heldEnd.order, [scope('old'), scope(t), 'result'])
// A refused start tells nothing: the held completion ends the attempt. That
// turn still reports the refusal (no second terminal event), and a resumed
// thread's seed goes on the next turn that starts after it. Without the list
// that is p2 (p1 started at the result, before the refusal); codex 0.154 lists
// background terminals, which delays the result, so p1 starts after it.
for (const env of [{}, { PUPPETEER_CODEX_VERSION: '0.154.0' }]) {
  const held = [event('turn/started', { turn: { id: t } }), event('turn/completed', { turn: { id: 'old' } })]
  const heldRefused = await runSidecar('held-completion-refused', { turns: [{ fail: true, before: held }] }, { env })
  assert.deepEqual(heldRefused.order, [scope(t), 'result'])
  assert.deepEqual(heldRefused.errors, ['turn/start failed: bad input'])
  const seedLog = join(mkdtempSync(join(tmpdir(), 'puppeteer-codex-context-log-')), 'rpc.jsonl')
  const heldSeed = await runSidecar('held-completion-refused-seed', { turns: [{ fail: true, before: held }] },
    { resume: true, prompts: 3, env: { ...env, PUPPETEER_CODEX_SEED_FRAMING: 'SEED', PUPPETEER_FIXTURE_LOG: seedLog } })
  assert.equal(heldSeed.results.length, 3)
  assert.deepEqual(heldSeed.errors, ['turn/start failed: bad input'])
  const turnTexts = readFileSync(seedLog, 'utf8').trim().split('\n').map((l) => JSON.parse(l))
    .filter((r) => r.method === 'turn/start').map((r) => r.params.input[0].text)
  const seeded = env.PUPPETEER_CODEX_VERSION ? 1 : 2
  assert.deepEqual(turnTexts, ['p0', 'p1', 'p2'].map((p, i) => i === 0 || i === seeded ? `SEED\n\n${p}` : p))
}
const staleEnd = await runSidecar('stale-completion', { turns: [{
  immediate: true, before: [event('turn/started', { turn: { id: 'old' } }), event('turn/completed', { turn: { id: 'old' } })],
  updates: [{ last: { totalTokens: 44 } }],
}] }, { resume: true })
assert.deepEqual(staleEnd.order, [scope('old'), 'result'])
// Only the reply confirms a turn/start binding, not the bound turn's own
// completion: a stale turn that ends before the reply leaves no reading.
const staleEndUsage = await runSidecar('stale-completion-usage', { turns: [{
  immediate: true, before: [event('turn/started', { turn: { id: 'old' } }),
    event('thread/tokenUsage/updated', { turnId: 'old', tokenUsage: { last: { totalTokens: 777 } } }),
    event('turn/completed', { turn: { id: 'old' } })],
  updates: [{ last: { totalTokens: 44 } }],
}] }, { resume: true })
assert.deepEqual(staleEndUsage.order, [scope('old'), 'result'])
const slashForeignEnd = await runSidecar('slash-foreign-completion', [
  event('thread/compacted', { turnId: 'fixture-turn' }),
  event('turn/completed', { turn: { id: 'old' } }),
], { slash: true })
assert.deepEqual(slashForeignEnd.order, [scope('fixture-turn'), ['fixture-turn', 'compact_boundary', undefined, undefined],
  'result'])
// A /compact compaction seen only as item/started still gets its boundary when
// a completion naming another turn ends the attempt. A turn/start attempt's
// stale compaction before the reply gets none.
const itemForeignEnd = await runSidecar('slash-item-foreign-completion', [
  event('item/started', { turnId: 'fixture-turn', item: { type: 'contextCompaction', id: 'c' } }),
  event('turn/completed', { turn: { id: 'old' } }),
], { slash: true })
assert.deepEqual(itemForeignEnd.order, [scope('fixture-turn'), ['fixture-turn', 'compact_boundary', undefined, undefined],
  'result'])
const staleItemEnd = await runSidecar('stale-item-completion', { turns: [{
  immediate: true, skipCompleted: true, before: [event('turn/started', { turn: { id: 'old' } }),
    event('item/started', { turnId: 'old', item: { type: 'contextCompaction', id: 'c' } }),
    event('turn/completed', { turn: { id: t } })],
  updates: [{ last: { totalTokens: 44 } }],
}] }, { resume: true })
assert.deepEqual(staleItemEnd.order, [scope('old'), scope(t), 'result'])
// A /compact reading that comes before thread/compacted names its turn still
// counts, after the boundary.
const usageFirst = await runSidecar('slash-usage-first', [
  event('thread/tokenUsage/updated', { turnId: 'fixture-turn', tokenUsage: { last: { totalTokens: 25701 } } }),
  event('thread/compacted', { turnId: 'fixture-turn' }),
], { slash: true })
assert.deepEqual(usageFirst.order, [scope('fixture-turn'), ['fixture-turn', 'compact_boundary', undefined, undefined],
  sample('fixture-turn', 25701), 'result'])

// The model the turn ran on: the configured one when the thread reply names
// none, and a plan turn's collaboration model over the thread's.
const cfg = { PUPPETEER_CODEX_MODEL: 'cfg' }
const unnamedModel = await runSidecar('no-thread-model', { model: null, turns: [{ updates: [{ last: { totalTokens: 9 } }] }] },
  { env: cfg, model: 'cfg' })
assert.deepEqual(unnamedModel.order, [scope(t), sample(t, 9), 'result'])
assert.equal(unnamedModel.init.model, 'cfg')
assert.equal(unnamedModel.results[0].model, 'cfg')
const planModel = await runSidecar('plan-model', { turns: [{ updates: [{ last: { totalTokens: 9 } }] }] },
  { env: { ...cfg, PUPPETEER_PERMISSION_MODE: 'plan' }, model: 'cfg' })
assert.deepEqual(planModel.order, [scope(t), sample(t, 9), 'result'])
assert.equal(planModel.init.model, 'fixture')
assert.equal(planModel.results[0].model, 'cfg')
console.log(JSON.stringify({ pass: true, compact: compact.order }))
