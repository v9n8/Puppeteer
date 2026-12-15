// Runtime fixture for the Codex context meter: the same ordered Codex
// event objects go through the app's real delivery paths into the real mounted
// components, and the assertions read the rendered output.
//
// How it runs: Vite (`ssrLoadModule`, no port/HMR/watcher, a per-run cache dir
// under the OS temp dir, removed on close) compiles the app's TS modules and SFCs with the app's aliases;
// `@vitejs/plugin-vue` is asked for client render functions, which Vue's own
// `createRenderer` mounts on a small in-memory element tree (./codexContextRuntime/
// dom.mjs). Events bubble through that tree, so clicks call the real bindings.
//
// Mocked boundaries (and nothing else):
// - Tauri native bridge: `window.__TAURI_INTERNALS__` (command execution and the
//   event bus). `@tauri-apps/api/core|event`, the app's IPC shim (src/lib/ipc/
//   core.ts, event.ts) and every store call above it are real. Commands are
//   answered by a fixture backend (./codexContextRuntime/backend.mjs) with
//   synthetic rows; `settings:changed` is emitted the way the host does.
// - Relay transport: `src/controller/connection.ts` (WebSocket + E2E) is replaced
//   by ./codexContextRuntime/connection.mjs. Frames still go through the real
//   `parseStreamPayload`, into the real Controller run store or the real
//   remote-desktop client (`startRemoteIpc` → `IpcCore` linkUp/listen/
//   handleEvent/invoke/handleResult).
// - Clock and layout: animation frames are queued and flushed by the test; the
//   element tree has no layout (menus open at 0,0), `getSelection` and
//   `getComputedStyle` are inert, storage is in memory.
// - Desktop router: a memory router with the `/projects/:projectId/:runId` route
//   around a host component that calls the real `createRunSession()`.
// Real: Pinia stores (liveRuns `startListening`/`activate`, runs, appSettings,
// modelCatalog), `loadRunLog` and the live tail join, `useCodexContext`,
// `RunStatusBar` → `SessionContextChip` → `DropdownMenu`/`DropdownItem`, the
// Controller `App.vue` → `SessionView` → `SessionUsageBar`, vue-i18n with the
// EN/VI locale files. No reading is injected: every figure comes from events.
//
// Run: node --test src/lib/__tests__/codexContextRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { installGlobals, dispatch, findAll, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { loadDesktop, mountDesktop, settle } = await import('./codexContextRuntime/desktop.mjs')
const { createBackend, codexRun, MODEL_WORK } = await import('./codexContextRuntime/backend.mjs')
const { startRemoteDesktop } = await import('./codexContextRuntime/remote.mjs')
const C = await import('./codexContextRuntime/controller.mjs')
const E = await import('./codexContextRuntime/events.mjs')

const FIXTURE_CONNECTION = fileURLToPath(new URL('./codexContextRuntime/connection.mjs', import.meta.url))
const REAL_CONNECTION = fileURLToPath(new URL('../../controller/connection.ts', import.meta.url))
const T = { timeout: 120_000 }

let vite, desktop, controller, fixture
before(async () => {
  vite = await startVite({ [REAL_CONNECTION]: FIXTURE_CONNECTION })
  desktop = await loadDesktop(vite)
  controller = await C.loadController(vite, FIXTURE_CONNECTION)
  fixture = controller.fixture
}, T)
after(async () => {
  await vite?.close()
})

const ctxA = { account: E.ACCT_A, thread: 'thr-1', stream: 'cs-1' }
const ctxB = { account: E.ACCT_A, thread: 'thr-2', stream: 'cs-2' }
const solRun = (id, fields) => codexRun(id, { model: E.SOL, codex_account_id: E.ACCT_A, ...fields })

/** What the desktop chip shows: its text, bar fill, title and severity colour. */
function chip(d) {
  const node = d.chip()
  if (!node) return null
  const figure = findAll(node, (n) => /font-mono/.test(n.attrs?.class ?? ''))[0]
  const cls = figure.attrs.class
  return {
    text: textOf(node), title: node.attrs.title, fill: d.chipFill()?.style.width ?? null,
    level: /text-destructive/.test(cls) ? 'over' : /text-warning/.test(cls) ? 'warn' : 'ok',
    dimmed: /text-muted-foreground/.test(cls),
  }
}
const raw = (d) => d.session.codexReading.value?.rawPercent?.toFixed(1) ?? null
async function menuText(d) {
  await d.openMenu()
  const text = d.menuText()
  dispatch(d.chip(), 'click') // the trigger toggles it closed again
  await settle()
  return text
}
async function emitAll(d, runId, events) {
  for (const event of events) d.emitRunEvent(runId, event)
  await settle()
}
const modelWork = (calls) => calls.filter((c) => MODEL_WORK.test(c.cmd)).map((c) => c.cmd)
function noErrors(view) {
  assert.deepEqual(view.errors.map((e) => `${e.info}: ${e.err?.stack ?? e.err}`), [])
}

test('D live: run:event listener → RunStatusBar chip, catalog first, then the session window; /compact once', T, async () => {
  const backend = createBackend({ runs: [solRun('run-fx-1', { status: 'running', session_id: 'thr-1' })] })
  const d = await mountDesktop(desktop, { backend, runId: 'run-fx-1' })
  try {
    // Before any sample, the catalog's 500,000 shows, labelled, with unknown usage and no percentage.
    assert.deepEqual(chip(d), { text: 'Unknown usage/500k', title: 'Context Unknown usage / 500k · Catalog default', fill: null, level: 'ok', dimmed: false })
    const before = await menuText(d)
    assert.match(before, /Catalog default/)
    assert.doesNotMatch(before, /Warns from/)

    const startup = d.tauri.calls.length
    await d.live.startListening('run-fx-1', E.PROJECT)
    await emitAll(d, 'run-fx-1', E.measuredTurn(ctxA, E.FIXTURE_A))
    // Live fixture A: the session's 475,000 wins over the catalog's 500,000 (max 872,000 / 95% ignored).
    assert.deepEqual(chip(d), { text: '112.7k/475k', title: 'Context 112.7k / 475k · 24%', fill: '24%', level: 'ok', dimmed: false })
    assert.equal(raw(d), E.FIXTURE_A.raw)
    assert.equal(d.session.codexReading.value.source, 'session')
    const open = await menuText(d)
    assert.match(open, /^Context 112\.7k \/ 475k · 24%Warns from 80% \(Settings › Limits\)\.Compact context$/)
    // Opening the meter after startup made no model or catalog call.
    assert.deepEqual(modelWork(d.tauri.calls.slice(startup)), [])

    // The menu's real click binding sends /compact once, and only when enabled.
    d.tauri.emit('run:done:run-fx-1', { run_id: 'run-fx-1', status: 'done' })
    backend.state.runs[0].status = 'done'
    await d.session.runsStore.fetchRuns(E.PROJECT) // the History list refetch after a turn ends
    await settle()
    const compactCalls = () => d.tauri.calls.filter((c) => JSON.stringify(c.args).includes('/compact'))
    d.editResend().start(1, 0, { text: 'earlier prompt', quotes: [] })
    await settle()
    assert.ok(d.session.editingMessage.value, 'editing a message')
    await d.openMenu()
    assert.equal(d.compactItem().disabled, true, 'editing a message')
    dispatch(d.compactItem(), 'click')
    await settle()
    assert.equal(compactCalls().length, 0)
    d.session.cancelEditResend()
    await settle()
    let release
    backend.state.holdResume = new Promise((resolve) => { release = resolve })
    if (!d.menu()) await d.openMenu()
    assert.equal(d.compactItem().disabled, false)
    dispatch(d.compactItem(), 'click')
    await settle()
    assert.equal(d.menu(), null, 'the menu closes on the click')
    await d.openMenu()
    assert.equal(d.compactItem().disabled, true, 'while the command is being sent')
    dispatch(d.compactItem(), 'click')
    release(null)
    backend.state.holdResume = null
    await settle()
    assert.deepEqual(compactCalls().map((c) => c.cmd), ['send_user_message'])
    assert.equal(compactCalls()[0].args.payload.content, '/compact')
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('D history: loadRunLog tail reopen, compaction replay, old history, then the live join', T, async () => {
  const preCompact = [...E.measuredTurn(ctxA, E.FIXTURE_A), E.compact(ctxA, 3)]
  const legacyZero = { type: 'context_usage', engine: 'codex', model: E.SOL, totalTokens: 0, maxTokens: 0 }
  const logs = {
    'run-fx-2': E.measuredTurn(ctxB, E.FIXTURE_B),
    'run-fx-c1': [...preCompact, E.sample(ctxA, 4, 25701, null)],
    'run-fx-c2': [...preCompact, legacyZero, E.sample(ctxA, 4, null, 475000)],
    'run-fx-c3': [...preCompact, legacyZero, E.sample(ctxA, 4, null, 475000), E.sample(ctxA, 5, 30000, 475000)],
    // Older Puppeteer history: no context stream, only the cumulative result.
    'run-fx-old': [{ type: 'system', subtype: 'init', session_id: 'thr-old', model: E.SOL }, E.assistant('m-old', 'Done.'), E.result(E.FIXTURE_A.usage)],
  }
  const runs = Object.keys(logs).map((id) => solRun(id, { session_id: id === 'run-fx-2' ? 'thr-2' : id === 'run-fx-old' ? 'thr-old' : 'thr-1' }))
  const backend = createBackend({ runs, logs })
  const d = await mountDesktop(desktop, { backend, runId: 'run-fx-2' })
  try {
    // Reopened history shows fixture B's reading.
    assert.deepEqual(chip(d), { text: '92.2k/475k', title: 'Context 92.2k / 475k · 19%', fill: '19%', level: 'ok', dimmed: false })
    assert.equal(raw(d), E.FIXTURE_B.raw)

    const startup = d.tauri.calls.length
    await menuText(d)
    await d.session.loadRunLog('run-fx-old')
    await settle()
    // Old history has no usable measurement; the catalog limit stays visible.
    assert.deepEqual(chip(d), { text: 'Unknown usage/500k', title: 'Context Unknown usage / 500k · Catalog default', fill: null, level: 'ok', dimmed: false })
    await d.session.loadRunLog('run-fx-2')
    await settle()
    assert.equal(chip(d).text, '92.2k/475k')
    // Reopening history re-reads the log page only.
    const reopened = d.tauri.calls.slice(startup)
    assert.deepEqual(modelWork(reopened), [])
    assert.ok(reopened.some((c) => c.cmd === 'get_run_log_page'))

    // Replay: the post-compaction count is fresh.
    await d.session.loadRunLog('run-fx-c1')
    await settle()
    assert.deepEqual(chip(d), { text: '25.7k/475k', title: 'Context 25.7k / 475k · 5%', fill: '5%', level: 'ok', dimmed: false })
    // Replay: zero-only and limit-only records after the boundary leave the estimate stale.
    await d.session.loadRunLog('run-fx-c2')
    await settle()
    assert.deepEqual(chip(d), {
      text: '~112.7k/475k', title: 'Context 112.7k / 475k · 24% · Re-measuring after /compact: this is an estimate until the next reply.',
      fill: '24%', level: 'ok', dimmed: true,
    })
    assert.match(await menuText(d), /Re-measuring after \/compact/)
    desktop.setLocale('vi') // the stale copy in VI
    await settle()
    assert.equal(chip(d).title, 'Context 112.7k / 475k · 24% · Đang đo lại sau /compact: số này là ước tính cho tới lượt trả lời kế tiếp.')
    desktop.setLocale('en')
    await settle()
    // Replay: the next valid count is fresh again.
    await d.session.loadRunLog('run-fx-c3')
    await settle()
    assert.deepEqual(chip(d), { text: '30k/475k', title: 'Context 30k / 475k · 6%', fill: '6%', level: 'ok', dimmed: false })

    // Resume run-fx-2: a new producer on the same thread/model, joined to the reopened tail.
    const ctxB2 = { ...ctxB, stream: 'cs-2b', turn: 'turn-2' }
    backend.state.runs.find((r) => r.id === 'run-fx-2').status = 'running'
    await d.live.activate('run-fx-2', E.PROJECT)
    await emitAll(d, 'run-fx-2', [E.init('thr-2', 'cs-2b'), E.scope(ctxB2, 1)])
    await d.session.loadRunLog('run-fx-2')
    await settle()
    assert.equal(chip(d).text, '92.2k/475k', 'the live session keeps the reopened reading')
    // Live compaction: boundary → stale, limit-only stays stale, a count clears it.
    await emitAll(d, 'run-fx-2', [E.compact(ctxB2, 2)])
    assert.equal(chip(d).text, '~92.2k/475k')
    await emitAll(d, 'run-fx-2', [E.sample(ctxB2, 3, null, 475000)])
    assert.equal(chip(d).dimmed, true)
    await emitAll(d, 'run-fx-2', [E.sample(ctxB2, 4, 25701, null)])
    assert.deepEqual(chip(d), { text: '25.7k/475k', title: 'Context 25.7k / 475k · 5%', fill: '5%', level: 'ok', dimmed: false })
    noErrors(d)
  } finally {
    await d.unmount()
  }
})

test('D sources (VI): override, invalid values, accounts, exact model, partial operands, fork, cumulative-only', T, async () => {
  const runs = [
    solRun('run-fx-1', { session_id: 'thr-1' }),
    solRun('run-fx-b', { codex_account_id: E.ACCT_B }),
    solRun('run-fx-astra', { model: E.ASTRA }),
    solRun('run-fx-nova', { model: E.NOVA, status: 'running', session_id: 'thr-n' }),
    solRun('run-fx-nova2', { model: E.NOVA, status: 'running', session_id: 'thr-n2' }),
    solRun('run-fx-fork', { status: 'running' }),
    solRun('run-fx-cum', { status: 'running', session_id: 'thr-c' }),
    solRun('run-fx-new', { status: 'fetched', started_at: null }),
  ]
  const logs = { 'run-fx-1': E.measuredTurn(ctxA, E.FIXTURE_A), 'run-fx-fork': [...E.measuredTurn(ctxA, E.FIXTURE_A), E.fork('thr-1')] }
  const backend = createBackend({ runs, logs })
  const d = await mountDesktop(desktop, { backend, runId: 'run-fx-1', locale: 'vi' })
  const setSetting = async (key, value) => {
    backend.state.settings[key] = value
    d.tauri.emit('settings:changed', { keys: [key] })
    await settle()
  }
  const view = async (runId) => {
    await d.session.loadRunLog(runId)
    await settle()
    return chip(d)
  }
  try {
    assert.equal(chip(d).text, '112.7k/475k')
    // A valid override beats session and catalog, and says so (VI copy).
    await setSetting('context_limit_override', '600000')
    assert.deepEqual(chip(d), { text: '112.7k/600k', title: 'Context 112.7k / 600k · 19% · Giới hạn đặt tay', fill: '19%', level: 'ok', dimmed: false })
    assert.match(await menuText(d), /^Context 112\.7k \/ 600k · 19%Giới hạn đặt tayCảnh báo từ 80% \(Cài đặt › Giới hạn\)\.Compact context$/)
    // Clear and unsupported override values restore the session limit.
    for (const value of ['', '0', '-5', '1.5', 'abc', 'Infinity']) {
      await setSetting('context_limit_override', value)
      assert.equal(chip(d).title, 'Context 112.7k / 475k · 24%', `override ${JSON.stringify(value)}`)
    }
    // The run's own (non-active) account catalog, then the exact model ID's catalog entry.
    assert.equal((await view('run-fx-b')).title, 'Context Chưa rõ mức sử dụng / 400k · Mặc định từ danh mục')
    assert.equal((await view('run-fx-astra')).text, 'Chưa rõ mức sử dụng/272k')
    // Clearing the override again, with only the catalog left to fall back to.
    await setSetting('context_limit_override', '600000')
    assert.equal(chip(d).title, 'Context Chưa rõ mức sử dụng / 600k · Giới hạn đặt tay')
    await setSetting('context_limit_override', '')
    assert.equal(chip(d).title, 'Context Chưa rõ mức sử dụng / 272k · Mặc định từ danh mục')

    // Count known, no limit anywhere (Nova has no catalog window): no fill, %, or warning.
    const ctxN = { account: E.ACCT_A, thread: 'thr-n', stream: 'cs-n', model: E.NOVA }
    await d.live.activate('run-fx-nova', E.PROJECT)
    await emitAll(d, 'run-fx-nova', [E.init('thr-n', 'cs-n', E.NOVA), E.scope(ctxN, 1), E.sample(ctxN, 2, 450000, null)])
    assert.deepEqual(await view('run-fx-nova'), { text: '450k/Chưa rõ giới hạn', title: 'Context 450k / Chưa rõ giới hạn', fill: null, level: 'ok', dimmed: false })
    assert.doesNotMatch(await menuText(d), /Cảnh báo/)
    // Limit known from the session, then from an override; count unknown.
    const ctxN2 = { account: E.ACCT_A, thread: 'thr-n2', stream: 'cs-n2', model: E.NOVA }
    await d.live.activate('run-fx-nova2', E.PROJECT)
    await emitAll(d, 'run-fx-nova2', [E.init('thr-n2', 'cs-n2', E.NOVA), E.scope(ctxN2, 1), E.sample(ctxN2, 2, null, 475000)])
    assert.deepEqual(await view('run-fx-nova2'), { text: 'Chưa rõ mức sử dụng/475k', title: 'Context Chưa rõ mức sử dụng / 475k', fill: null, level: 'ok', dimmed: false })
    await setSetting('context_limit_override', '600000')
    assert.equal(chip(d).title, 'Context Chưa rõ mức sử dụng / 600k · Giới hạn đặt tay')
    assert.equal(chip(d).fill, null)
    await setSetting('context_limit_override', '')

    // A fork's copied parent prefix gives no reading; its own thread without a sample stays unknown.
    assert.equal((await view('run-fx-fork')).text, 'Chưa rõ mức sử dụng/500k')
    await d.live.activate('run-fx-fork', E.PROJECT)
    await emitAll(d, 'run-fx-fork', [E.init('thr-fork', 'cs-fork')])
    assert.equal((await view('run-fx-fork')).text, 'Chưa rõ mức sử dụng/500k')
    // A Codex turn with only cumulative accounting stays unknown.
    await d.live.activate('run-fx-cum', E.PROJECT)
    await emitAll(d, 'run-fx-cum', [E.init('thr-c', 'cs-c'), E.assistant('m-c', 'Done.'), E.result(E.FIXTURE_A.usage)])
    assert.equal((await view('run-fx-cum')).text, 'Chưa rõ mức sử dụng/500k')
    // A selected run that has not started shows the catalog meter without the compact action.
    assert.equal((await view('run-fx-new')).text, 'Chưa rõ mức sử dụng/500k')
    await d.openMenu()
    assert.equal(d.compactItem(), null)
    noErrors(d)
  } finally {
    await d.unmount()
    desktop.setLocale('en')
  }
})

test('D remote desktop: IpcCore delivery, IPC history reopen and remote settings changes', T, async () => {
  const backend = createBackend({
    runs: [solRun('run-fx-1', { status: 'running', session_id: 'thr-1' }), solRun('run-fx-2', { session_id: 'thr-2' })],
    logs: { 'run-fx-2': E.measuredTurn(ctxB, E.FIXTURE_B) },
  })
  const remote = await startRemoteDesktop(vite, fixture, backend)
  const d = await mountDesktop(desktop, { backend: null, tauri: remote.local, runId: 'run-fx-1' })
  try {
    await d.live.startListening('run-fx-1', E.PROJECT)
    await settle()
    assert.ok(remote.subscribed.has('run:event:run-fx-1'), 'subscribed over IPC')
    for (const event of E.measuredTurn(ctxA, E.FIXTURE_A)) assert.equal(remote.emit('run:event:run-fx-1', event), true)
    await settle()
    // Remote desktop: live fixture A over IpcCore.
    assert.deepEqual(chip(d), { text: '112.7k/475k', title: 'Context 112.7k / 475k · 24%', fill: '24%', level: 'ok', dimmed: false })
    assert.equal(raw(d), E.FIXTURE_A.raw)

    const startup = remote.ipcCalls.length
    await menuText(d)
    await d.session.loadRunLog('run-fx-2')
    await settle()
    // Remote desktop: reopened fixture B, from the controlled machine's log over IPC.
    assert.deepEqual(chip(d), { text: '92.2k/475k', title: 'Context 92.2k / 475k · 19%', fill: '19%', level: 'ok', dimmed: false })
    assert.equal(raw(d), E.FIXTURE_B.raw)
    await d.session.loadRunLog('run-fx-1')
    await settle()
    assert.equal(chip(d).text, '112.7k/475k')
    // No model or catalog call over IPC either.
    assert.deepEqual(modelWork(remote.ipcCalls.slice(startup)), [])

    // The remote window changes the two allowlisted settings through the IPC shim.
    const { invoke } = await vite.load('src/lib/ipc/core.ts')
    await invoke('update_setting', { key: 'context_limit_override', value: '600000' })
    await settle()
    assert.deepEqual(chip(d), { text: '112.7k/600k', title: 'Context 112.7k / 600k · 19% · Manual override', fill: '19%', level: 'ok', dimmed: false })
    await invoke('update_setting', { key: 'context_warn_percent', value: '15' })
    await settle()
    assert.equal(chip(d).level, 'warn')
    assert.match(await menuText(d), /Warns from 15% \(Settings › Limits\)/)
    await invoke('update_setting', { key: 'context_limit_override', value: '' })
    await settle()
    assert.deepEqual(chip(d), { text: '112.7k/475k', title: 'Context 112.7k / 475k · 24%', fill: '24%', level: 'warn', dimmed: false })
    assert.equal(backend.state.settings.context_warn_percent, '15')
    // Every app command went to the controlled machine; locally only window/event plumbing.
    assert.deepEqual(remote.local.calls.filter((c) => !c.cmd.startsWith('plugin:')), [])
    noErrors(d)
  } finally {
    await d.unmount()
    remote.close()
  }
})

/** A fixture Host for the Controller: the frames a real Host sends on (re)attach. */
function controllerHost(runs, history) {
  return {
    onConnect(conn) {
      queueMicrotask(() => {
        conn.deliver(C.modelOptionsFrame())
        conn.deliver({ kind: 'run_list', runs: runs.map(([id, status]) => C.runInfo(id, status)) })
        for (const [id, , model, account] of runs) conn.deliver(C.runMeta(id, model, account))
        for (const [id, events] of Object.entries(history)) for (const f of C.historyFrames(id, events)) conn.deliver(f)
      })
    },
  }
}
const stream = (runId, events) => events.map((event) => ({ kind: 'stream', run_id: runId, event }))

test('P Controller: frames → run store → App → SessionView → SessionUsageBar, reconnect and another run', T, async () => {
  const history = {}
  const runs = [['run-fx-1', 'running', E.SOL, E.ACCT_A], ['run-fx-2', 'done', E.SOL, E.ACCT_A]]
  const p = await C.mountController(controller, { runId: 'run-fx-1', host: controllerHost(runs, history) })
  try {
    // Catalog limit before any sample on the phone, EN then VI.
    assert.equal(p.meterText(), 'Unknown usage / 500kCatalog default')
    assert.equal(p.meterFill(), null)
    controller.setLocale('vi')
    await settle()
    assert.equal(p.meterTitle(), 'Context Chưa rõ mức sử dụng / 500k · Mặc định từ danh mục')
    controller.setLocale('en')
    await settle()

    await p.deliver(...stream('run-fx-1', E.measuredTurn(ctxA, E.FIXTURE_A)))
    // Live fixture A on the phone, which keeps its own 80% policy and has no override.
    assert.equal(p.meterText(), '112.7k / 475k24%')
    assert.equal(p.meterTitle(), 'Context 112.7k / 475k · 24% · Warns from 80%.')
    assert.equal(p.meterFill().style.width, '24%')
    // The Controller asked the Host for nothing model-related.
    assert.deepEqual(p.conn().sent.filter((c) => /model|catalog/.test(c.action)), [])

    // Reconnect: the Host re-sends its frames and the run's log as split history.
    history['run-fx-1'] = E.measuredTurn(ctxA, E.FIXTURE_A)
    p.conn().drop()
    await settle()
    p.conn().attach()
    await settle()
    assert.equal(p.meterTitle(), 'Context 112.7k / 475k · 24% · Warns from 80%.')

    // Live compaction on the phone: stale, then fresh (EN and VI stale copy).
    await p.deliver(...stream('run-fx-1', [E.compact(ctxA, 3), E.sample(ctxA, 4, null, 475000)]))
    assert.equal(p.meterText(), '~112.7k / 475k24%Re-measuring after /compact: this is an estimate until the next reply.')
    controller.setLocale('vi')
    await settle()
    assert.match(p.meterTitle(), /Đang đo lại sau \/compact/)
    controller.setLocale('en')
    await p.deliver(...stream('run-fx-1', [E.sample(ctxA, 5, 25701, null)]))
    assert.equal(p.meterText(), '25.7k / 475k5%')
    assert.deepEqual(p.errors, [])
  } finally {
    await p.unmount()
  }

  // Another run: B's split history, while run-fx-1 keeps streaming unfocused.
  const q = await C.mountController(controller, {
    runId: 'run-fx-2', host: controllerHost(runs, { 'run-fx-2': E.measuredTurn(ctxB, E.FIXTURE_B) }),
  })
  try {
    // Reopened fixture B on the phone.
    assert.equal(q.meterTitle(), 'Context 92.2k / 475k · 19% · Warns from 80%.')
    assert.equal(q.meterFill().style.width, '19%')
    await q.deliver(...stream('run-fx-1', [E.init('thr-1', 'cs-9'), E.scope({ ...ctxA, stream: 'cs-9' }, 1), E.sample({ ...ctxA, stream: 'cs-9' }, 2, 300000, 475000)]))
    assert.equal(q.meterText(), '92.2k / 475k19%')
    assert.deepEqual(q.errors, [])
  } finally {
    await q.unmount()
  }
})

test('P Controller sources: account, exact model, partial operands, fork, old and cumulative-only history', T, async () => {
  const ctxN = { account: E.ACCT_A, thread: 'thr-n', stream: 'cs-n', model: E.NOVA }
  const cases = [
    // [case, meta model, meta account, history, live events, expected meter text]
    ['other-account', E.SOL, E.ACCT_B, [], [], 'Unknown usage / 400kCatalog default'],
    ['exact-model', E.ASTRA, E.ACCT_A, [], [], 'Unknown usage / 272kCatalog default'],
    ['count-no-limit', E.NOVA, E.ACCT_A, [], [E.init('thr-n', 'cs-n', E.NOVA), E.scope(ctxN, 1), E.sample(ctxN, 2, 450000, null)], '450k / Unknown limit'],
    ['limit-no-count', E.NOVA, E.ACCT_A, [], [E.init('thr-n', 'cs-n', E.NOVA), E.scope(ctxN, 1), E.sample(ctxN, 2, null, 475000)], 'Unknown usage / 475k'],
    ['fork', E.SOL, E.ACCT_A, [...E.measuredTurn(ctxA, E.FIXTURE_A), E.fork('thr-1')], [E.init('thr-fork', 'cs-fork')], 'Unknown usage / 500kCatalog default'],
    ['old-history', E.SOL, E.ACCT_A, [{ type: 'system', subtype: 'init', session_id: 'thr-old', model: E.SOL }, E.result(E.FIXTURE_A.usage)], [], 'Unknown usage / 500kCatalog default'],
    ['cumulative-only', E.SOL, E.ACCT_A, [], [E.init('thr-c', 'cs-c'), E.assistant('m-c', 'Done.'), E.result(E.FIXTURE_A.usage)], 'Unknown usage / 500kCatalog default'],
  ]
  for (const [name, model, account, log, live, expected] of cases) {
    const runId = `run-fx-${name}`
    const p = await C.mountController(controller, {
      runId, host: controllerHost([[runId, live.length ? 'running' : 'done', model, account]], log.length ? { [runId]: log } : {}),
    })
    try {
      await p.deliver(...stream(runId, live))
      assert.equal(p.meterText(), expected, name)
      if (expected.includes('Unknown')) {
        assert.equal(p.meterFill(), null, `${name}: no fill`)
        assert.doesNotMatch(p.meterTitle(), /%/, `${name}: no percentage or warning`)
      }
      assert.deepEqual(p.errors, [], name)
    } finally {
      await p.unmount()
    }
  }
})
