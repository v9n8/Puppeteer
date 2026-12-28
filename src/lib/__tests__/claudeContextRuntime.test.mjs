// Runtime fixture for the Claude context window (RT-37): the same ordered Claude
// event objects go through the app's real delivery paths into the real mounted
// components, and the assertions read the rendered output. It reuses the RT-36
// harness in ./codexContextRuntime/ (see codexContextRuntime.test.mjs for how
// Vite compiles the app and Vue mounts it on the in-memory element tree).
//
// Mocked boundaries (and nothing else), the same set as RT-36:
// - Tauri native bridge: `window.__TAURI_INTERNALS__` (command execution and the
//   event bus), answered by the fixture backend (./codexContextRuntime/
//   backend.mjs) with synthetic rows; `settings:changed` is emitted the way the
//   host does. `@tauri-apps/api/core|event` and every store above it are real.
// - Relay transport: `src/controller/connection.ts` is replaced by
//   ./codexContextRuntime/connection.mjs. Frames still go through the real
//   `parseStreamPayload` into the real Controller run store.
// - Clock and layout: animation frames are flushed by the test; the element tree
//   has no layout; storage is in memory.
// - Desktop router: a memory router around a host calling `createRunSession()`.
// Real: Pinia stores (liveRuns, runs, appSettings), `loadRunLog`, `useCodexContext`,
// `RunStatusBar` → `SessionContextChip`, the Controller `App.vue` → `SessionView`
// → `SessionUsageBar`, vue-i18n with the EN/VI locale files. Live events use the
// allowlisted form the host streams; history uses the full log line.
//
// Run: node --test src/lib/__tests__/claudeContextRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { installGlobals, dispatch, findAll, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { loadDesktop, mountDesktop, settle } = await import('./codexContextRuntime/desktop.mjs')
const { createBackend, codexRun } = await import('./codexContextRuntime/backend.mjs')
const C = await import('./codexContextRuntime/controller.mjs')
const { PROJECT } = await import('./codexContextRuntime/events.mjs')
const E = await import('./codexContextRuntime/claudeEvents.mjs')

const FIXTURE_CONNECTION = fileURLToPath(new URL('./codexContextRuntime/connection.mjs', import.meta.url))
const REAL_CONNECTION = fileURLToPath(new URL('../../controller/connection.ts', import.meta.url))
const T = { timeout: 120_000 }
// Before a record the limit is not measured (FU-55): the tokens alone, and this note.
const UNMEASURED = 'Limit not measured yet'
const UNMEASURED_VI = 'Chưa đo được trần'

let vite, desktop, controller
before(async () => {
  vite = await startVite({ [REAL_CONNECTION]: FIXTURE_CONNECTION })
  desktop = await loadDesktop(vite)
  controller = await C.loadController(vite, FIXTURE_CONNECTION)
}, T)
after(async () => {
  await vite?.close()
})

const claudeRun = (id, fields) => codexRun(id, { engine: 'claude', model: E.OPUS, ...fields })

/** What the desktop chip shows: its text, bar fill, title and severity colour. */
function chip(d) {
  const node = d.chip()
  if (!node) return null
  const figure = findAll(node, (n) => /font-mono/.test(n.attrs?.class ?? ''))[0]
  const cls = figure.attrs.class
  return {
    text: textOf(figure), title: node.attrs.title, fill: d.chipFill()?.style.width ?? null,
    level: /text-destructive/.test(cls) ? 'over' : /text-warning/.test(cls) ? 'warn' : 'ok',
    dimmed: /text-muted-foreground/.test(cls),
  }
}
const title = (used, limit, pct, source) =>
  [`Context ${used} / ${limit} (${pct}%) — click to compact`, source].filter(Boolean).join(' · ')
const unmeasured = (used, note = UNMEASURED) => `Context ${used} · ${note}`
async function menuText(d) {
  await d.openMenu()
  const text = d.menuText()
  dispatch(d.chip(), 'click')
  await settle()
  return text
}
async function emitAll(d, runId, events) {
  for (const event of events) d.emitRunEvent(runId, event)
  await settle()
}
function noErrors(view) {
  assert.deepEqual(view.errors.map((e) => `${e.info}: ${e.err?.stack ?? e.err}`), [])
}

test('D Claude live: C1 then C2, compact twice, next usage', T, async () => {
  const backend = createBackend({ runs: [claudeRun('run-cl-1', { status: 'running', session_id: 'sess-1' })], settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-1' })
  try {
    await d.live.startListening('run-cl-1', PROJECT)
    // A window record before any usage keeps the meter hidden.
    await emitAll(d, 'run-cl-1', [E.init('sess-1'), E.live(E.C1)])
    assert.equal(chip(d), null)

    await emitAll(d, 'run-cl-1', [E.usage('m1', E.C1.tokens), E.result()])
    assert.deepEqual(chip(d), { text: '115.5k/400k', title: title('115.5k', '400k', 29), fill: '29%', level: 'ok', dimmed: false })

    await emitAll(d, 'run-cl-1', [E.usage('m2', E.C2.tokens), E.result(), E.live(E.C2)])
    assert.deepEqual(chip(d), { text: '142.2k/400k', title: title('142.2k', '400k', 36), fill: '36%', level: 'ok', dimmed: false })
    assert.equal(d.session.claudeLimit.value.source, 'session')
    // No source line: the heading, then the warning line straight away. Not 367k (buffer not subtracted).
    assert.match(await menuText(d), /^Context 142\.2k \/ 400k · 36%Warns from 80% \(Settings › Limits\)\.Compact context$/)

    // /compact without post_tokens: the figure before it, dimmed and re-measuring, same window.
    await emitAll(d, 'run-cl-1', [E.compact()])
    assert.deepEqual(chip(d), {
      text: '~142.2k/400k', title: 'Context about 142.2k / 400k — re-measuring after /compact', fill: '36%', level: 'ok', dimmed: true,
    })
    assert.match(await menuText(d), /Re-measuring after \/compact/)
    // A second /compact carrying post_tokens.
    await emitAll(d, 'run-cl-1', [E.compact(E.POST_COMPACT)])
    assert.deepEqual(chip(d), {
      text: '~25.7k/400k', title: 'Context about 25.7k / 400k — re-measuring after /compact', fill: '6%', level: 'ok', dimmed: true,
    })
    // The next reply measures fresh against the kept window, with no new record.
    await emitAll(d, 'run-cl-1', [E.usage('m3', 30000)])
    assert.deepEqual(chip(d), { text: '30k/400k', title: title('30k', '400k', 8), fill: '8%', level: 'ok', dimmed: false })
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('D Claude history and fallback: reopen C2, log without window, [1m] pick, C3, C4', T, async () => {
  const noWindow = [E.init('sess-n'), E.usage('m-n', E.C2.tokens), E.result()]
  const logs = {
    'run-cl-c2': E.measuredTurn('sess-c2', E.C2),
    'run-cl-c1': E.measuredTurn('sess-c1', E.C1),
    'run-cl-c3': E.measuredTurn('sess-c3', E.C3),
    'run-cl-c4': E.measuredTurn('sess-c4', E.C4),
    // Unusable records are ignored without error; the estimate stays.
    'run-cl-none': [...noWindow, E.record(E.C2, { maxTokens: 0 }), E.record(E.C2, { model: '' })],
    'run-cl-1m': E.measuredTurn('sess-1m', E.C2),
    'run-cl-1m-none': noWindow,
  }
  const runs = Object.keys(logs).map((id) => claudeRun(id, { session_id: id.replace('run-cl', 'sess'), model: logs[id][0].model }))
  const backend = createBackend({ runs, logs, settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-c2' })
  const view = async (runId) => {
    await d.session.loadRunLog(runId)
    await settle()
    return chip(d)
  }
  try {
    assert.deepEqual(chip(d), { text: '142.2k/400k', title: title('142.2k', '400k', 36), fill: '36%', level: 'ok', dimmed: false })
    assert.doesNotMatch(await menuText(d), new RegExp(UNMEASURED))
    assert.equal((await view('run-cl-c1')).title, title('115.5k', '400k', 29))
    assert.deepEqual(await view('run-cl-c3'), { text: '142.2k/1M', title: title('142.2k', '1M', 14), fill: '14%', level: 'ok', dimmed: false })
    assert.deepEqual(await view('run-cl-c4'), { text: '142.2k/200k', title: title('142.2k', '200k', 71), fill: '71%', level: 'ok', dimmed: false })

    // No usable window in the log: the tokens alone, no bar, no warning line.
    assert.deepEqual(await view('run-cl-none'), {
      text: '142.2k', title: unmeasured('142.2k'), fill: null, level: 'ok', dimmed: false,
    })
    assert.match(await menuText(d), /^Context 142\.2kLimit not measured yet(?!Warns)/)

    // A [1m] pick: no limit before a record, the reported window wins after one.
    d.session.selectModel('run-cl-1m-none', 'claude', 'opus[1m]')
    assert.equal((await view('run-cl-1m-none')).title, unmeasured('142.2k'))
    d.session.selectModel('run-cl-1m', 'claude', 'opus[1m]')
    assert.equal((await view('run-cl-1m')).title, title('142.2k', '400k', 36))
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('D Claude model change, late record, fork and another run', T, async () => {
  const parent = E.measuredTurn('sess-1', E.C2)
  const logs = {
    'run-cl-fork': [...parent, E.fork('sess-1'), E.init('sess-f'), E.usage('m-f', E.C2.tokens)],
    'run-cl-b': [E.init('sess-b'), E.usage('m-b', E.C2.tokens)],
  }
  const runs = [
    claudeRun('run-cl-1', { status: 'running', session_id: 'sess-1' }),
    claudeRun('run-cl-fork', { session_id: 'sess-f' }),
    claudeRun('run-cl-b', { session_id: 'sess-b' }),
  ]
  const backend = createBackend({ runs, logs, settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-1' })
  try {
    await d.live.startListening('run-cl-1', PROJECT)
    await emitAll(d, 'run-cl-1', E.measuredTurn('sess-1', E.C2, E.live))
    assert.equal(chip(d).title, title('142.2k', '400k', 36))
    // The run moves to Sonnet: Opus's window stops applying.
    await emitAll(d, 'run-cl-1', [E.init('sess-1', E.SONNET)])
    assert.equal(chip(d).title, unmeasured('142.2k'))
    // A late Opus record changes nothing.
    await emitAll(d, 'run-cl-1', [E.live(E.C2)])
    assert.equal(chip(d).title, unmeasured('142.2k'))
    await emitAll(d, 'run-cl-1', [E.usage('m-s', E.C4.tokens, E.SONNET), E.result(), E.live(E.C4), E.live(E.C2)])
    assert.deepEqual(chip(d), { text: '142.2k/200k', title: title('142.2k', '200k', 71), fill: '71%', level: 'ok', dimmed: false })

    // A fork log copies the parent's measured prefix; another run has its own log. Neither inherits its window: both show the tokens alone.
    for (const runId of ['run-cl-fork', 'run-cl-b']) {
      await d.session.loadRunLog(runId)
      await settle()
      assert.equal(chip(d).title, unmeasured('142.2k'), runId)
    }
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('D Claude settings (VI): override set/clear/invalid, warn 30/36, full window', T, async () => {
  const full = (tokens) => [E.init('sess-x'), E.usage('m-x', tokens), E.result(), E.record(E.C2)]
  const logs = {
    'run-cl-c2': E.measuredTurn('sess-c2', E.C2),
    'run-cl-399': full(399000),
    'run-cl-400': full(400000),
    'run-cl-none': [E.init('sess-n'), E.usage('m-n', E.C2.tokens)],
  }
  const runs = Object.keys(logs).map((id) => claudeRun(id, { session_id: id.replace('run-cl', 'sess') }))
  const backend = createBackend({ runs, logs, settings: { default_engine: 'claude', language: 'vi' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-c2', locale: 'vi' })
  const setSetting = async (key, value) => {
    backend.state.settings[key] = value
    d.tauri.emit('settings:changed', { keys: [key] })
    await settle()
  }
  const vi = (used, limit, pct, source) =>
    [`Context ${used} / ${limit} (${pct}%) — bấm để nén`, source].filter(Boolean).join(' · ')
  try {
    assert.equal(chip(d).title, vi('142.2k', '400k', 36))
    await setSetting('context_limit_override', '300000')
    assert.deepEqual(chip(d), { text: '142.2k/300k', title: vi('142.2k', '300k', 47, 'Giới hạn đặt tay'), fill: '47%', level: 'ok', dimmed: false })
    assert.match(await menuText(d), /^Context 142\.2k \/ 300k · 47%Giới hạn đặt tayCảnh báo từ 80%/)
    // Cleared without a new event: back to the reported window, no source line.
    await setSetting('context_limit_override', '')
    assert.equal(chip(d).title, vi('142.2k', '400k', 36))
    for (const value of ['0', '-5', 'abc', '1.5']) {
      await setSetting('context_limit_override', value)
      assert.equal(chip(d).title, vi('142.2k', '400k', 36), `override ${JSON.stringify(value)}`)
    }
    await setSetting('context_limit_override', '')

    // The warning reads the raw ratio: 35.6% warns from 30, not from 36 although the label says 36%.
    await setSetting('context_warn_percent', '30')
    assert.equal(chip(d).level, 'warn')
    await setSetting('context_warn_percent', '36')
    assert.deepEqual([chip(d).level, chip(d).fill], ['ok', '36%'])
    await setSetting('context_warn_percent', '80')

    // 399,000 of 400k shows 100% but is not full; 400,000 is.
    await d.session.loadRunLog('run-cl-399')
    await settle()
    assert.deepEqual([chip(d).text, chip(d).fill, chip(d).level], ['399k/400k', '100%', 'warn'])
    await d.session.loadRunLog('run-cl-400')
    await settle()
    assert.deepEqual([chip(d).text, chip(d).fill, chip(d).level], ['400k/400k', '100%', 'over'])
    // The unmeasured note in VI.
    await d.session.loadRunLog('run-cl-none')
    await settle()
    assert.equal(chip(d).title, unmeasured('142.2k', UNMEASURED_VI))
    noErrors(d)
  } finally {
    await d.unmount()
    desktop.setLocale('en')
  }
})

// A warm park announces the end right after `result`, before the record arrives: the
// host then sends it on the per-run channel (no listener left) and app-wide on `run:context`.
function lateRecord(d, runId, event) {
  d.emitRunEvent(runId, event)
  d.tauri.emit('run:context', { run_id: runId, event })
  return settle()
}
const contextOf = (d, runId) => JSON.stringify(d.live.sessions.get(runId)?.codexContext ?? null)

test('D Claude late record after a warm park: reload, next turn, model switch, other runs', T, async () => {
  const runs = [
    claudeRun('run-cl-1', { status: 'running', session_id: 'sess-1' }),
    claudeRun('run-cl-b', { status: 'running', session_id: 'sess-b' }),
  ]
  // The log tail a forced reload reads before the record was appended.
  const logs = { 'run-cl-1': [E.init('sess-1'), E.usage('m2', E.C2.tokens), E.result()] }
  const backend = createBackend({ runs, logs, settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-1' })
  try {
    await d.live.startListening('run-cl-1', PROJECT)
    await d.live.startListening('run-cl-b', PROJECT)
    await emitAll(d, 'run-cl-b', [E.init('sess-b'), E.usage('m-b', E.C4.tokens)])
    await emitAll(d, 'run-cl-1', [E.init('sess-1'), E.usage('m2', E.C2.tokens), E.result()])
    assert.equal(chip(d).title, unmeasured('142.2k'))
    d.tauri.emit('run:done:run-cl-1', { run_id: 'run-cl-1', status: 'done' })
    await settle()
    assert.equal(d.live.isListening('run-cl-1'), false)
    const s = d.live.sessions.get('run-cl-1')
    const before = { entries: s.entries.length, status: s.status, endReason: s.endReason }
    const other = contextOf(d, 'run-cl-b')

    await lateRecord(d, 'run-cl-1', E.live(E.C2))
    assert.deepEqual(chip(d), { text: '142.2k/400k', title: title('142.2k', '400k', 36), fill: '36%', level: 'ok', dimmed: false })
    assert.equal(d.session.claudeLimit.value.source, 'session')
    assert.deepEqual({ entries: s.entries.length, status: s.status, endReason: s.endReason }, before)
    assert.equal(contextOf(d, 'run-cl-b'), other)
    // A run with no live state gets none from a stray record.
    d.tauri.emit('run:context', { run_id: 'run-ghost', event: E.live(E.C2) })
    await settle()
    assert.equal(d.live.sessions.has('run-ghost'), false)

    // A forced reload reads a tail without the record: the live window still wins.
    await d.session.loadRunLog('run-cl-1', { force: true })
    await settle()
    assert.equal(chip(d).title, title('142.2k', '400k', 36))

    // The next turn on the same model keeps the window; a switch to Sonnet drops it.
    await d.live.activate('run-cl-1', PROJECT)
    await emitAll(d, 'run-cl-1', [E.init('sess-1'), E.usage('m3', 30000)])
    assert.equal(chip(d).title, title('30k', '400k', 8))
    await emitAll(d, 'run-cl-1', [E.init('sess-1', E.SONNET)])
    assert.equal(chip(d).title, unmeasured('30k'))
    d.tauri.emit('run:done:run-cl-1', { run_id: 'run-cl-1', status: 'done' })
    await settle()
    // A late Opus record after the switch changes nothing.
    await lateRecord(d, 'run-cl-1', E.live(E.C2))
    assert.equal(chip(d).title, unmeasured('30k'))
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('D Claude record before the end (no park): applied once through the run channel', T, async () => {
  const backend = createBackend({ runs: [claudeRun('run-cl-1', { status: 'running', session_id: 'sess-1' })], settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-1' })
  try {
    await d.live.startListening('run-cl-1', PROJECT)
    await emitAll(d, 'run-cl-1', [E.init('sess-1'), E.usage('m2', E.C2.tokens), E.result(), E.compact(E.POST_COMPACT), E.compactResult()])
    assert.equal(chip(d).text, '~25.7k')
    assert.match(chip(d).title, new RegExp(UNMEASURED))
    const ctx = () => contextOf(d, 'run-cl-1')
    const ignoredAppWide = ctx()
    // While the run listens, the app-wide copy is skipped; the buffered run event folds it.
    d.tauri.emit('run:context', { run_id: 'run-cl-1', event: E.live(E.C2) })
    await settle()
    assert.equal(ctx(), ignoredAppWide)
    await lateRecord(d, 'run-cl-1', E.live(E.C2, { totalTokens: E.MEASURED }))
    d.tauri.emit('run:done:run-cl-1', { run_id: 'run-cl-1', status: 'done' })
    await settle()
    assert.deepEqual(chip(d), { text: '88k/400k', title: title('88k', '400k', 22), fill: '22%', level: 'ok', dimmed: false })
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

// After /compact the record measured after the compacting turn carries its total, in the
// run log and in the allowlisted form the host streams live.
const compacted = (session) => [...E.measuredTurn(session, E.C2), E.compact(E.POST_COMPACT), E.compactResult()]
const measuredAfterCompact = (session) => [...compacted(session), E.record(E.C2, { totalTokens: E.MEASURED })]
// A tail that starts after a Sonnet init: a late Opus record, then Sonnet's reply.
const sonnetTail = [E.record(E.C2), E.usage('m-s', E.C4.tokens, E.SONNET), E.result()]

test('D Claude after /compact: live and reopened log read the measured record; a tail without an init', T, async () => {
  const logs = { 'run-cl-done': measuredAfterCompact('sess-d'), 'run-cl-tail': sonnetTail }
  const runs = [
    claudeRun('run-cl-1', { status: 'running', session_id: 'sess-1' }),
    claudeRun('run-cl-done', { session_id: 'sess-d' }),
    claudeRun('run-cl-tail', { session_id: 'sess-t', model: E.SONNET }),
  ]
  const backend = createBackend({ runs, logs, settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-1' })
  try {
    await d.live.startListening('run-cl-1', PROJECT)
    await emitAll(d, 'run-cl-1', [...E.measuredTurn('sess-1', E.C2, E.live), E.compact(E.POST_COMPACT), E.compactResult()])
    assert.equal(chip(d).text, '~25.7k/400k')
    assert.doesNotMatch(chip(d).title, new RegExp(UNMEASURED))
    await emitAll(d, 'run-cl-1', [E.live(E.C2, { totalTokens: E.MEASURED })])
    assert.deepEqual(chip(d), { text: '88k/400k', title: title('88k', '400k', 22), fill: '22%', level: 'ok', dimmed: false })
    assert.doesNotMatch(await menuText(d), /Re-measuring/)
    // The next reply takes over.
    await emitAll(d, 'run-cl-1', [E.usage('m3', 30000)])
    assert.deepEqual(chip(d), { text: '30k/400k', title: title('30k', '400k', 8), fill: '8%', level: 'ok', dimmed: false })

    await d.session.loadRunLog('run-cl-done')
    await settle()
    assert.deepEqual(chip(d), { text: '88k/400k', title: title('88k', '400k', 22), fill: '22%', level: 'ok', dimmed: false })
    assert.doesNotMatch(await menuText(d), /Re-measuring/)
    // No init in the tail and no live init: the Sonnet reply names the model, so the late Opus window does not apply.
    await d.session.loadRunLog('run-cl-tail')
    await settle()
    assert.equal(chip(d).title, unmeasured('142.2k'))
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

/** A fixture Host for the Controller: the frames a real Host sends on (re)attach. */
function controllerHost(runs, history = {}) {
  return {
    onConnect(conn) {
      queueMicrotask(() => {
        conn.deliver(C.modelOptionsFrame())
        conn.deliver({ kind: 'run_list', runs: runs.map(([id, status]) => C.runInfo(id, status, 'claude')) })
        for (const [id, , model] of runs) conn.deliver(C.runMeta(id, model, null, 'claude'))
        for (const [id, events] of Object.entries(history)) for (const f of C.historyFrames(id, events)) conn.deliver(f)
      })
    },
  }
}
const stream = (runId, events) => events.map((event) => ({ kind: 'stream', run_id: runId, event }))
/** The phone's Claude meter: the usage bar's text and severity colour. */
function bar(p) {
  const node = findAll(p.root, (n) => /border-t border-border\/60/.test(n.attrs?.class ?? ''))[0]
  if (!node) return null
  const figure = findAll(node, (n) => /font-mono/.test(n.attrs?.class ?? ''))[0]
  return { text: textOf(node), warn: /text-warning|text-destructive/.test(figure?.attrs.class ?? '') }
}

test('P Claude: frames → SessionUsageBar live, history, fallback and VI', T, async () => {
  const runs = [['run-cl-1', 'running', E.OPUS]]
  const p = await C.mountController(controller, { runId: 'run-cl-1', host: controllerHost(runs) })
  try {
    // Before the first record: the tokens alone, with the note.
    await p.deliver(...stream('run-cl-1', [E.init('sess-1'), E.usage('m1', E.C1.tokens), E.result()]))
    assert.deepEqual(bar(p), { text: `115.5k${UNMEASURED}`, warn: false })
    await p.deliver(...stream('run-cl-1', [E.live(E.C1)]))
    assert.deepEqual(bar(p), { text: '115.5k / 400k29%', warn: false })
    await p.deliver(...stream('run-cl-1', [E.usage('m2', E.C2.tokens), E.result(), E.live(E.C2)]))
    assert.deepEqual(bar(p), { text: '142.2k / 400k36%', warn: false })
    assert.deepEqual(p.errors, [])
  } finally {
    await p.unmount()
  }

  const cases = [
    // [history, locale, expected bar text]
    [E.measuredTurn('sess-h', E.C2), 'en', '142.2k / 400k36%'],
    [E.measuredTurn('sess-h', E.C1), 'en', '115.5k / 400k29%'],
    [E.measuredTurn('sess-h', E.C3), 'en', '142.2k / 1M14%'],
    [E.measuredTurn('sess-h', E.C4), 'en', '142.2k / 200k71%'],
    [[E.init('sess-h'), E.usage('m-h', E.C2.tokens), E.result()], 'en', `142.2k${UNMEASURED}`],
    [E.measuredTurn('sess-h', E.C2), 'vi', '142.2k / 400k36%'],
    [[E.init('sess-h'), E.usage('m-h', E.C2.tokens), E.result()], 'vi', `142.2k${UNMEASURED_VI}`],
  ]
  for (const [history, locale, expected] of cases) {
    const runId = 'run-cl-h'
    const model = history.find((e) => e.subtype === 'init').model
    const q = await C.mountController(controller, { runId, locale, host: controllerHost([[runId, 'done', model]], { [runId]: history }) })
    try {
      assert.equal(bar(q).text, expected, `${locale} ${expected}`)
      assert.deepEqual(q.errors, [])
    } finally {
      await q.unmount()
      controller.setLocale('en')
    }
  }
})

test('P Claude: model change, late record, compact reset, desktop override ignored', T, async () => {
  // The desktop's override is not part of what the Host sends the phone; it keeps its own policy.
  const runs = [['run-cl-1', 'running', E.OPUS]]
  const p = await C.mountController(controller, { runId: 'run-cl-1', host: controllerHost(runs) })
  try {
    await p.deliver(...stream('run-cl-1', E.measuredTurn('sess-1', E.C2, E.live)))
    assert.deepEqual(bar(p), { text: '142.2k / 400k36%', warn: false })
    // /compact resets the phone's occupancy until usage returns; the window stays.
    await p.deliver(...stream('run-cl-1', [E.compact(E.POST_COMPACT)]))
    assert.equal(bar(p), null)
    await p.deliver(...stream('run-cl-1', [E.usage('m3', 30000)]))
    assert.deepEqual(bar(p), { text: '30k / 400k8%', warn: false })
    // Model change, then a late Opus record, then Sonnet's own window.
    await p.deliver(...stream('run-cl-1', [E.init('sess-1', E.SONNET)]))
    assert.equal(bar(p).text, `30k${UNMEASURED}`)
    await p.deliver(...stream('run-cl-1', [E.live(E.C2)]))
    assert.equal(bar(p).text, `30k${UNMEASURED}`)
    await p.deliver(...stream('run-cl-1', [E.live(E.C4)]))
    assert.equal(bar(p).text, '30k / 200k15%')
    assert.deepEqual(p.errors, [])
  } finally {
    await p.unmount()
  }
})

test('P Claude after /compact: live and history read the measured record; a tail without an init', T, async () => {
  const runs = [['run-cl-1', 'running', E.OPUS]]
  const p = await C.mountController(controller, { runId: 'run-cl-1', host: controllerHost(runs) })
  try {
    await p.deliver(...stream('run-cl-1', [...E.measuredTurn('sess-1', E.C2, E.live), E.compact(E.POST_COMPACT), E.compactResult()]))
    assert.equal(bar(p), null)
    await p.deliver(...stream('run-cl-1', [E.live(E.C2, { totalTokens: E.MEASURED })]))
    assert.deepEqual(bar(p), { text: '88k / 400k22%', warn: false })
    await p.deliver(...stream('run-cl-1', [E.usage('m3', 30000)]))
    assert.deepEqual(bar(p), { text: '30k / 400k8%', warn: false })
    // Measured again after a second /compact, then the run moves to Sonnet: back to the reset.
    await p.deliver(...stream('run-cl-1', [E.compact(E.POST_COMPACT), E.compactResult(), E.live(E.C2, { totalTokens: E.MEASURED })]))
    assert.equal(bar(p).text, '88k / 400k22%')
    await p.deliver(...stream('run-cl-1', [E.init('sess-1', E.SONNET)]))
    assert.equal(bar(p), null)
    assert.deepEqual(p.errors, [])
  } finally {
    await p.unmount()
  }
  const cases = [
    [measuredAfterCompact('sess-h'), E.OPUS, '88k / 400k22%'],
    [compacted('sess-h'), E.OPUS, '25.7k / 400k6%'],
    [sonnetTail, E.SONNET, `142.2k${UNMEASURED}`],
  ]
  for (const [history, model, expected] of cases) {
    const runId = 'run-cl-h'
    const q = await C.mountController(controller, { runId, host: controllerHost([[runId, 'done', model]], { [runId]: history }) })
    try {
      assert.equal(bar(q).text, expected)
      assert.deepEqual(q.errors, [])
    } finally {
      await q.unmount()
    }
  }
})

test('D Claude synced from the CLI: an old probe window ignored, tokens at any width, no compact (FU-55)', T, async () => {
  // The line syncs before FU-55 appended: a window probed in a CLI unlike the session's.
  const probe = { type: 'context_usage', engine: 'claude', model: E.OPUS, maxTokens: 1000000, totalTokens: null, source: 'cli-probe' }
  const logs = {
    'run-cl-sync': [E.usage('m-s', E.C2.tokens), probe],
    'run-cl-app': [E.usage('m-a', E.C2.tokens), probe],
  }
  const runs = [
    claudeRun('run-cl-sync', { session_id: 'sess-s', mirrored: true }),
    claudeRun('run-cl-app', { session_id: 'sess-a' }),
  ]
  const backend = createBackend({ runs, logs, settings: { default_engine: 'claude' } })
  const d = await mountDesktop(desktop, { backend, runId: 'run-cl-sync' })
  try {
    assert.deepEqual(chip(d), { text: '142.2k', title: unmeasured('142.2k'), fill: null, level: 'ok', dimmed: false })
    // No bar takes the number's place on a narrow window, so the number stays.
    const figure = findAll(d.chip(), (n) => /font-mono/.test(n.attrs?.class ?? ''))[0]
    assert.doesNotMatch(figure.attrs.class, /max-\[901px\]:hidden/)
    // A synced session refuses /compact: the menu does not offer it.
    assert.doesNotMatch(await menuText(d), /Compact context/)
    await d.session.loadRunLog('run-cl-app')
    await settle()
    assert.equal(chip(d).title, unmeasured('142.2k'))
    assert.match(await menuText(d), /Compact context/)
    noErrors(d)
  } finally {
    await d.unmount()
  }
})
