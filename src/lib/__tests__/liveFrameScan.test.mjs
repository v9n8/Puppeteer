// AF-08: a frame's flush folds only what arrived in that frame; it must not
// walk the whole transcript for the session id / model, nor once per event.
// Run: node --test src/lib/__tests__/liveFrameScan.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { scanNewSystem, queuedOutput, applyQueuedOutput } = await import('../liveFrameScan.ts')
const { applyPromptEcho } = await import('../promptEcho.ts')
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

const init = (session_id, model) => ({ type: 'system', subtype: 'init', session_id, model, cwd: '/w', tools: [] })
const se = (event) => ({ type: 'stream_event', event, parent_tool_use_id: null })
const assistant = (content) => ({ type: 'assistant', message: { role: 'assistant', content }, parent_tool_use_id: null })
const res = (id, content) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content, is_error: false }] }, parent_tool_use_id: null })

/** `entries` behind a proxy counting element reads; `count()` reads the tally. */
function counted(entries) {
  let reads = 0
  const proxy = new Proxy(entries, {
    get(t, k, r) {
      if (typeof k === 'string' && /^\d+$/.test(k)) reads++
      return Reflect.get(t, k, r)
    },
  })
  return { proxy, count: () => reads }
}

test('scanNewSystem: a new array is scanned once in full, then only the batch counts', () => {
  const s = createStreamState()
  applyStreamEvent(s, init('A', 'm1'))
  applyStreamEvent(s, assistant([{ type: 'text', text: 'hi' }]))
  applyStreamEvent(s, init('B', 'm2'))
  const c = counted(s.entries)
  assert.deepEqual(scanNewSystem(c.proxy, []), { sessionId: 'B', model: 'm2' })

  const batch = [assistant([{ type: 'text', text: 'more' }]), init('C', 'm3')]
  for (const evt of batch) applyStreamEvent({ entries: c.proxy, toolIndex: s.toolIndex }, evt)
  const before = c.count()
  assert.deepEqual(scanNewSystem(c.proxy, batch), { sessionId: 'C', model: 'm3' })
  assert.equal(c.count(), before, 'the old part is not read again')

  assert.deepEqual(scanNewSystem(c.proxy, [assistant([{ type: 'text', text: 'x' }])]), {})
  // A swapped array (paging, a dropped echo) is a new one: scanned in full.
  assert.deepEqual(scanNewSystem([...s.entries], []), { sessionId: 'C', model: 'm3' })
})

test('scanNewSystem keeps each key from the newest entry that has it', () => {
  const s = createStreamState()
  applyStreamEvent(s, init('A', 'm1'))
  applyStreamEvent(s, { type: 'system', subtype: 'init', cwd: '/w' })
  assert.deepEqual(scanNewSystem(s.entries, []), { sessionId: 'A', model: 'm1' })
  assert.deepEqual(scanNewSystem(s.entries, [{ type: 'system', subtype: 'init', model: 'm9' }]), { model: 'm9' })
})

test('benchmark: a 500-event frame on 5 000 entries reads < 5 % of what the old flush read', () => {
  const base = createStreamState()
  applyStreamEvent(base, init('S', 'm'))
  for (let i = 1; i < 5000; i++) base.entries.push({ kind: 'text', text: `t${i}` })
  const batch = []
  for (let i = 0; batch.length < 500; i++) {
    batch.push(assistant([{ type: 'text', text: `a${i}` }]))
    batch.push(se({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'x' } }))
    batch.push(assistant([{ type: 'tool_use', id: `u${i}`, name: 'Bash', input: { command: 'ls' } }]))
    batch.push(res(`u${i}`, 'ok'))
  }
  const copy = () => ({ entries: base.entries.map((e) => ({ ...e })), toolIndex: new Map(base.toolIndex) })

  // The flush loop before AF-08, kept here as the yardstick.
  const old = copy()
  const co = counted(old.entries)
  const os = { entries: co.proxy, toolIndex: old.toolIndex }
  for (const evt of batch) {
    const pending = os.entries.some((e) => e.kind === 'user' && e.echoPending)
    if (!pending) applyStreamEvent(os, evt)
  }
  for (const e of os.entries) if (e.kind === 'system') void e.sessionId
  // The scan a first sight of the array costs is paid once per array, not per frame.
  const now = copy()
  const cn = counted(now.entries)
  scanNewSystem(cn.proxy, [])
  const warm = cn.count()
  const ns = { entries: cn.proxy, toolIndex: now.toolIndex }
  for (const evt of batch) applyPromptEcho(ns, evt)
  scanNewSystem(cn.proxy, batch)

  assert.deepEqual(now.entries, old.entries)
  const after = cn.count() - warm
  assert.ok(after < 0.05 * co.count(), `after ${after} vs before ${co.count()}`)
})

test('queued output lines fold like the old run:output handler; stream payloads are left alone', () => {
  const entries = []
  assert.equal(applyQueuedOutput(entries, { type: 'assistant' }), false)
  assert.equal(applyQueuedOutput(entries, { line: 'x', isStderr: true }), false)
  assert.equal(applyQueuedOutput(entries, null), false)
  assert.equal(applyQueuedOutput(entries, queuedOutput('careful', false, 'warn')), true)
  assert.equal(applyQueuedOutput(entries, queuedOutput('noise', false, 'debug')), true)
  assert.equal(applyQueuedOutput(entries, queuedOutput('plain stdout', false)), true)
  assert.equal(applyQueuedOutput(entries, queuedOutput('boom', true, 'error')), true)
  assert.deepEqual(entries, [{ kind: 'log', level: 'warn', text: 'careful' }, { kind: 'error', text: 'boom' }])
})

test('liveRuns queues run:output into the frame batch and scans only the batch', () => {
  const src = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8')
  const output = src.slice(src.indexOf('`run:output:${runId}`'), src.indexOf('`run:done:${runId}`'))
  assert.match(output, /eventBuffer\.push\(queuedOutput\(/)
  assert.doesNotMatch(output, /s\.entries\.push\(/)
  // Gate at arrival: queued first, a flush would turn an output-only run into a stream.
  const gate = output.indexOf('if (!s.hasStreamEvents) return')
  assert.ok(gate >= 0, 'run:output keeps the hasStreamEvents gate')
  assert.ok(gate < output.indexOf('eventBuffer.push('), 'the gate comes before queuing')
  const flush = src.slice(src.indexOf('function flushEvents()'), src.indexOf('const scheduleFlush'))
  assert.ok(flush.indexOf('applyQueuedOutput(s.entries, payload)') >= 0)
  assert.ok(flush.indexOf('applyQueuedOutput(s.entries, payload)') < flush.indexOf('applyPromptEcho('))
  assert.match(flush, /scanNewSystem\(s\.entries, batch\)/)
  assert.doesNotMatch(flush, /for \(const e of s\.entries\)/)
})
