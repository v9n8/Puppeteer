// Runtime check of the desktop live view for debug / trace diagnostics: a
// `run:output` event with level `debug` / `trace` still lands in the raw output
// buffer but adds no chat entry; `info` / `warn` keep theirs. Streams through
// the real liveRuns listeners on the RT-36 harness in ./codexContextRuntime/
// (only the Tauri bridge, the router and the element tree are fixtures).
//
// Run: node --test src/lib/__tests__/debugLogLinesRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { installGlobals } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { loadDesktop, mountDesktop, settle } = await import('./codexContextRuntime/desktop.mjs')
const { createBackend, codexRun } = await import('./codexContextRuntime/backend.mjs')
const X = await import('./codexContextRuntime/events.mjs')
const CL = await import('./codexContextRuntime/claudeEvents.mjs')

const T = { timeout: 120_000 }
const RUN = 'run-cl-1'

let vite, desktop
before(async () => {
  vite = await startVite()
  desktop = await loadDesktop(vite)
}, T)
after(async () => {
  await vite?.close()
})

test('live debug / trace output adds no chat entry but stays in the output buffer', T, async () => {
  const backend = createBackend({ runs: [codexRun(RUN, { engine: 'claude', model: CL.OPUS, status: 'running', session_id: 'sess-cl' })] })
  const d = await mountDesktop(desktop, { backend, runId: RUN })
  try {
    await d.live.activate(RUN, X.PROJECT)
    d.emitRunEvent(RUN, CL.init('sess-cl'))
    await settle()
    const out = (line, level) => d.tauri.emit(`run:output:${RUN}`, { run_id: RUN, line, is_stderr: false, level })
    out('usage capture skipped: Error: usage request timed out', 'debug')
    out('codex: span closed', 'trace')
    out('Turn finished', 'info')
    out('codex-cli 0.1.0 is older than 0.50.0', 'warn')
    await settle()
    const s = d.live.sessions.get(RUN)
    assert.deepEqual(s.entries.filter((e) => e.kind === 'log').map((e) => [e.level, e.text]), [
      ['info', 'Turn finished'],
      ['warn', 'codex-cli 0.1.0 is older than 0.50.0'],
    ])
    assert.deepEqual(s.outputLines.map((o) => o.text), [
      'usage capture skipped: Error: usage request timed out',
      'codex: span closed',
      'Turn finished',
      'codex-cli 0.1.0 is older than 0.50.0',
    ])
  } finally {
    await d.unmount()
  }
})
