// Runtime fixture for releasing unread finished transcripts (lib/liveEviction):
// Codex and Claude runs stream through the real liveRuns listeners, finish
// unread, and the oldest lose their transcript once more than five hold one.
// Opening a released run reads its log; a new turn on one revives the same
// session and joins the log tail. Reuses the RT-36 harness in
// ./codexContextRuntime/ (see codexContextRuntime.test.mjs): only the Tauri
// bridge, the router and the element tree are fixtures.
//
// Run: node --test src/lib/__tests__/liveEvictionRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { loadDesktop, mountDesktop, settle } = await import('./codexContextRuntime/desktop.mjs')
const { createBackend, codexRun } = await import('./codexContextRuntime/backend.mjs')
const X = await import('./codexContextRuntime/events.mjs')
const CL = await import('./codexContextRuntime/claudeEvents.mjs')

const T = { timeout: 120_000 }
const UNREAD_AT = '2026-12-15T01:00:00Z'

let vite, desktop, unseen
before(async () => {
  vite = await startVite()
  desktop = await loadDesktop(vite)
  unseen = await vite.load('src/lib/unseenRuns.ts')
}, T)
after(async () => {
  await vite?.close()
})

// Oldest first.
const ORDER = ['run-cx-1', 'run-cl-2', 'run-cx-3', 'run-cl-4', 'run-cx-5', 'run-cl-6', 'run-cx-7']
// Newer runs, finished after those.
const EXTRA = ['run-cx-8', 'run-cl-9', 'run-cx-10', 'run-cl-11', 'run-cx-12', 'run-cl-13']
const isCodex = (id) => id.startsWith('run-cx')
const ctx = (id) => ({ account: X.ACCT_A, thread: `thr-${id}`, stream: `cs-${id}` })
// Each turn calls a tool: its id is the anchor a live copy and the log tail join on
// (a real turn also has the prompt echo).
const toolCall = (id, n) => [
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: `tool-${n}-${id}`, name: 'Bash', input: { command: 'ls' } }] } },
  { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: `tool-${n}-${id}`, content: 'a.txt\n', is_error: false }] } },
]
const turn = (id) => [...toolCall(id, 1), ...(isCodex(id) ? X.measuredTurn(ctx(id), X.FIXTURE_A) : CL.measuredTurn(`sess-${id}`, CL.C2, CL.live))]
const logTurn = (id) => [...toolCall(id, 1), ...(isCodex(id) ? X.measuredTurn(ctx(id), X.FIXTURE_A) : CL.measuredTurn(`sess-${id}`, CL.C2))]
const nextTurn = (id) => (isCodex(id)
  ? [...toolCall(id, 2), X.assistant(`msg-2-${id}`, 'Second reply.'), X.result(X.FIXTURE_B.usage)]
  : [...toolCall(id, 2), CL.usage(`msg-2-${id}`, CL.C1.tokens), CL.result()])
const run = (id) => (isCodex(id)
  ? codexRun(id, { model: X.SOL, codex_account_id: X.ACCT_A, session_id: `thr-${id}` })
  : codexRun(id, { engine: 'claude', model: CL.OPUS, session_id: `sess-${id}` }))

function setup() {
  const logs = Object.fromEntries([...ORDER, ...EXTRA].map((id) => [id, logTurn(id)]))
  const runs = [...ORDER, ...EXTRA, 'run-host', 'run-next', 'run-next-2'].map(run)
  return createBackend({ runs, logs })
}

/** The desktop chip's text and title (null when hidden). */
function chip(d) {
  const node = d.chip()
  return node ? { text: textOf(node), title: node.attrs.title } : null
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
function noErrors(d) {
  assert.deepEqual(d.errors.map((e) => `${e.info}: ${e.err?.stack ?? e.err}`), [])
}

/** One background turn that ends unread: the backend stamps the mark, then `run:done`. Returns its entry count. */
async function finishUnread(d, backend, id) {
  await d.live.activate(id, X.PROJECT)
  for (const event of turn(id)) d.emitRunEvent(id, event)
  await settle()
  backend.state.runs.find((r) => r.id === id).unread_at = UNREAD_AT
  d.tauri.emit('run:unread', { run_id: id, project_id: X.PROJECT, unread: true, unread_at: UNREAD_AT })
  d.tauri.emit(`run:done:${id}`, { run_id: id, status: 'done' })
  await settle()
  await sleep(3) // a distinct LRU clock per run
  return d.live.sessions.get(id).entries.length
}

function unseenCount(d, backend) {
  const unread = new Set(ORDER.filter((id) => d.live.sessions.get(id)?.notifyDone))
  const meta = new Map(backend.state.runs.map((r) => [r.id, r]))
  return unseen.unseenRunIds(unread, d.live.sessions, meta).size
}

test('7 unread finished runs (Codex + Claude): the oldest off screen release their transcript; opening reads the log', T, async () => {
  const backend = setup()
  const d = await mountDesktop(desktop, { backend, runId: 'run-host' })
  const done = []
  d.live.onAnyDone((runId) => done.push(runId))
  try {
    // The window is behind another app: what is on screen stays unread.
    document.hasFocus = () => false
    const counts = { 'run-cx-1': await finishUnread(d, backend, 'run-cx-1') }
    await d.session.loadRunLog('run-cx-1')
    await settle()
    assert.equal(d.session.isViewingHistory.value, false, 'the held Codex run shows live')
    const heldChip = chip(d)
    const heldRaw = d.session.codexReading.value?.rawPercent
    assert.equal(heldChip.text, '112.7k/475k')
    const heldContext = JSON.parse(JSON.stringify(d.live.sessions.get('run-cx-1').codexContext))
    for (const id of ORDER.slice(1)) counts[id] = await finishUnread(d, backend, id)
    assert.ok(Object.values(counts).every((n) => n > 0))
    assert.equal(unseenCount(d, backend), 7)

    // A new run starting is an eviction pass. The run on screen is the oldest but keeps its transcript.
    await d.live.activate('run-next', X.PROJECT)
    await settle()
    const cl2 = d.live.sessions.get('run-cl-2')
    assert.equal(cl2.entriesDropped, true)
    assert.deepEqual([cl2.entries.length, cl2.outputLines.length, cl2.status, cl2.notifyDone], [0, 0, 'done', true])
    for (const id of [ORDER[0], ...ORDER.slice(2)]) {
      const s = d.live.sessions.get(id)
      assert.equal(s.entriesDropped, false, id)
      assert.equal(s.entries.length, counts[id], id)
    }
    assert.equal(d.session.isViewingHistory.value, false, 'the view is left as it was')
    assert.equal(unseenCount(d, backend), 7, 'the unread count is unchanged')

    // The view leaves it: once five newer runs hold a transcript, it is released too.
    await d.session.loadRunLog('run-host')
    await settle()
    for (const id of EXTRA.slice(0, 5)) counts[id] = await finishUnread(d, backend, id)
    const cx1 = d.live.sessions.get('run-cx-1')
    assert.equal(cx1.entriesDropped, true)
    assert.deepEqual([cx1.entries.length, cx1.status, cx1.notifyDone], [0, 'done', true])
    assert.deepEqual(JSON.parse(JSON.stringify(cx1.codexContext)), heldContext, 'Codex context kept')
    assert.equal(unseenCount(d, backend), 7, 'the unread count is unchanged')
    assert.deepEqual(done, [...ORDER, ...EXTRA.slice(0, 5)], 'no "run finished" fired again')

    // The released Codex run opened in a focused window: from the log, same reading; read, so discarded.
    document.hasFocus = () => true
    await d.session.loadRunLog('run-cx-1')
    await settle()
    assert.equal(d.session.isViewingHistory.value, true)
    assert.equal(d.session.historyEntries.value.length, counts['run-cx-1'])
    assert.deepEqual(chip(d), heldChip)
    assert.equal(d.session.codexReading.value?.rawPercent, heldRaw)
    assert.equal(d.live.sessions.has('run-cx-1'), false)

    // The released Claude run: the same.
    await d.session.loadRunLog('run-cl-2')
    await settle()
    assert.equal(d.session.isViewingHistory.value, true)
    assert.equal(d.session.historyEntries.value.length, counts['run-cl-2'])
    assert.equal(d.live.sessions.has('run-cl-2'), false)
    assert.equal(unseenCount(d, backend), 5)

    // Raw output past the cap and slack, through the store on a Claude and a Codex run:
    // the 2 000 newest lines, in a new array (no front splice).
    for (const id of ['run-cl-11', 'run-cx-12']) {
      const kept = d.live.sessions.get(id)
      const raw = kept.outputLines
      assert.equal(raw.length, 0, id)
      for (let i = 0; i < 2501; i++) d.live.appendOutput(id, `line ${i}`)
      assert.notEqual(kept.outputLines, raw, `${id}: swapped, not spliced`)
      assert.equal(kept.outputLines.length, 2000, id)
      assert.equal(kept.outputLines[0].text, 'line 501', id)
    }
    noErrors(d)
  } finally {
    document.hasFocus = () => true
    await d.unmount()
  }
})

test('a new turn on a released run (Codex + Claude) revives the same session clean and joins the log', T, async () => {
  const backend = setup()
  const d = await mountDesktop(desktop, { backend, runId: 'run-host' })
  try {
    const counts = {}
    for (const id of ORDER) counts[id] = await finishUnread(d, backend, id)
    await d.live.activate('run-next', X.PROJECT)
    await settle()
    for (const id of ORDER.slice(0, 2)) {
      const before = d.live.sessions.get(id)
      assert.equal(before.entriesDropped, true, id)
      // The Claude run is on screen from its log (window unfocused, so still unread) when its turn starts.
      const shown = id === ORDER[1]
      if (shown) {
        document.hasFocus = () => false
        await d.session.loadRunLog(id)
        await settle()
        assert.equal(d.session.isViewingHistory.value, true, id)
      }
      await d.live.activate(id, X.PROJECT)
      const s = d.live.sessions.get(id)
      assert.equal(s, before, `${id}: revived in place`)
      assert.deepEqual([s.entriesDropped, s.status], [false, 'running'], id)
      // Off screen it stays a clean copy until opened (on screen the view joins the log tail at once).
      if (!shown) assert.deepEqual([s.entries.length, s.outputLines.length, s.paging], [0, 0, null], id)
      assert.equal(d.live.isListening(id), true, `${id}: listeners kept`)
      // Another pass while it runs leaves it alone.
      await d.live.activate(id === ORDER[0] ? 'run-next-2' : 'run-host', X.PROJECT)
      assert.equal(d.live.sessions.get(id), before, `${id}: not reclaimed while live`)
      if (shown) {
        await settle()
        assert.equal(d.session.isViewingHistory.value, false, `${id}: the view follows the revived copy`)
        assert.equal(s.entries.length, counts[id], `${id}: the log tail joined`)
        for (const event of nextTurn(id)) d.emitRunEvent(id, event)
        await settle()
        assert.equal(s.entries.at(-1).kind, 'result', id)
        assert.ok(s.entries.some((e) => e.id === `tool-2-${id}`) && s.entries.length > counts[id], id)
        continue
      }

      // The new turn streams into a clean copy; the backend logs it after the first.
      backend.state.logs[id] = [...logTurn(id), ...nextTurn(id)]
      for (const event of nextTurn(id)) d.emitRunEvent(id, event)
      await settle()
      const fresh = s.entries.length
      assert.ok(fresh > 0, id)
      assert.equal(s.entries[0].id, `tool-2-${id}`, `${id}: starts at the new turn, no earlier entry`)

      // Opened: live view, the earlier turn joined from the log.
      await d.session.loadRunLog(id)
      await settle()
      assert.equal(d.session.isViewingHistory.value, false, id)
      assert.equal(s.entries.length, counts[id] + fresh, `${id}: log tail + new turn`)
      assert.notEqual(s.paging, null, id)
    }
    noErrors(d)
  } finally {
    document.hasFocus = () => true
    await d.unmount()
  }
})

test('a run still stopping (terminal, backend live) and the run on screen are kept; closing the view frees the latter', T, async () => {
  const backend = setup()
  const d = await mountDesktop(desktop, { backend, runId: 'run-host' })
  let mounted = true
  try {
    document.hasFocus = () => false
    const shown = await finishUnread(d, backend, 'run-cx-1')
    await d.session.loadRunLog('run-cx-1')
    await settle()
    // Stop: the composer sets the status before the sidecar's `run:done` arrives.
    await d.live.activate('run-cl-2', X.PROJECT)
    for (const event of turn('run-cl-2')) d.emitRunEvent('run-cl-2', event)
    await settle()
    d.live.setStatus('run-cl-2', 'cancelled')
    const stopping = d.live.sessions.get('run-cl-2').entries.length
    await sleep(3)
    for (const id of [...ORDER.slice(2), EXTRA[0]]) await finishUnread(d, backend, id)
    await d.live.activate('run-next', X.PROJECT)
    await settle()
    assert.equal(d.live.sessions.get('run-cx-3').entriesDropped, true, 'over the cap: the oldest off screen goes')
    const s = d.live.sessions.get('run-cl-2')
    assert.deepEqual([s.status, s.entriesDropped, s.entries.length], ['cancelled', false, stopping])
    assert.equal(d.live.isListening('run-cl-2'), true, 'its listeners stay for the coming run:done')
    const cx1 = d.live.sessions.get('run-cx-1')
    assert.deepEqual([cx1.entriesDropped, cx1.entries.length], [false, shown], 'on screen')

    // The view closes: once five newer runs hold a transcript, it is released.
    await d.unmount()
    mounted = false
    for (const id of EXTRA.slice(1)) await finishUnread(d, backend, id)
    assert.equal(d.live.sessions.get('run-cx-1').entriesDropped, true)
    assert.equal(d.live.sessions.get('run-cl-2').entriesDropped, false, 'still stopping')
    noErrors(d)
  } finally {
    document.hasFocus = () => true
    if (mounted) await d.unmount()
  }
})

test('a run shown by two views stays held until both leave, however often one view lets go', T, async () => {
  const backend = setup()
  const d = await mountDesktop(desktop, { backend, runId: 'run-host' })
  let mounted = true
  try {
    document.hasFocus = () => false
    const shown = await finishUnread(d, backend, 'run-cx-1')
    await d.session.loadRunLog('run-cx-1') // view A, the mounted run view
    await settle()
    // View B (another split view of the same run), and a view whose release runs twice.
    const leaveB = d.live.holdOnScreen('run-cx-1')
    const leaveTwice = d.live.holdOnScreen('run-cx-1')
    leaveTwice()
    leaveTwice()
    await d.unmount() // view A goes
    mounted = false
    for (const id of [...ORDER.slice(1), ...EXTRA]) await finishUnread(d, backend, id)
    const cx1 = d.live.sessions.get('run-cx-1')
    assert.deepEqual([cx1.entriesDropped, cx1.entries.length], [false, shown], 'view B still shows it')
    leaveB()
    await d.live.activate('run-next', X.PROJECT)
    assert.equal(cx1.entriesDropped, true, 'no view left: the next pass releases it')
    noErrors(d)
  } finally {
    document.hasFocus = () => true
    if (mounted) await d.unmount()
  }
})
