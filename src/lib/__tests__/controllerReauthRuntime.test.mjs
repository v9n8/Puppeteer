// Runtime check of the phone controller after a reconnect: the real `App.vue`
// on the fixture connection (./codexContextRuntime/connection.mjs), for a Claude
// and a Codex run. Each accepted gate resets the Host's subscriptions to the
// link's run, so a phone reading another run must re-open it (and let go of the
// link's run), and a stream gap must backfill the run on screen. The gate itself
// replays the link's run only when it lands on screen: one replay per reconnect at most.
// Setup as in codexContextRuntime.test.mjs (Vite SSR-compiles the app; only the
// relay transport is replaced).
// Run: node --test src/lib/__tests__/controllerReauthRuntime.test.mjs
import { test, before, after } from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { installGlobals, dispatch, findAll, textOf } from './codexContextRuntime/dom.mjs'

installGlobals()
const { startVite } = await import('./codexContextRuntime/vite.mjs')
const { settle } = await import('./codexContextRuntime/desktop.mjs')
const C = await import('./codexContextRuntime/controller.mjs')
const E = await import('./codexContextRuntime/events.mjs')
const CL = await import('./codexContextRuntime/claudeEvents.mjs')

const FIXTURE_CONNECTION = fileURLToPath(new URL('./codexContextRuntime/connection.mjs', import.meta.url))
const REAL_CONNECTION = fileURLToPath(new URL('../../controller/connection.ts', import.meta.url))
const T = { timeout: 120_000 }
const L = 'run-link'
const R = 'run-other'

let vite, controller
before(async () => {
  vite = await startVite({ [REAL_CONNECTION]: FIXTURE_CONNECTION })
  controller = await C.loadController(vite, FIXTURE_CONNECTION)
}, T)
after(async () => {
  await vite?.close()
})

const ENGINES = {
  claude: {
    model: CL.OPUS,
    log: (marker) => {
      const reply = CL.usage('msg-r', 1000)
      return [CL.init('sess-r'), { ...reply, message: { ...reply.message, content: [{ type: 'text', text: marker }] } }, CL.result()]
    },
  },
  codex: {
    model: E.SOL,
    log: (marker) => [E.init('thr-r', 'cs-r'), E.assistant('msg-r', marker), E.result(1000)],
  },
}

/** A fixture Host: on every gate the run list plus a live prompt from R; `open_run` replays that run's log. */
function host(engine, logs) {
  const { model } = ENGINES[engine]
  return {
    onConnect(conn) {
      queueMicrotask(() => {
        conn.deliver(C.modelOptionsFrame())
        conn.deliver({ kind: 'run_list', runs: [C.runInfo(L, 'running', engine), C.runInfo(R, 'running', engine)] })
        for (const id of [L, R]) conn.deliver(C.runMeta(id, model, null, engine))
        conn.deliver({ kind: 'permission_request', run_id: R, request_id: 'rq-1', tool: 'Bash', input: { command: 'ls' } })
      })
    },
    onCommand(conn, cmd) {
      if (cmd.action === 'open_run' && logs[cmd.run_id]) for (const f of C.historyFrames(cmd.run_id, logs[cmd.run_id])) conn.deliver(f)
    },
  }
}

// Replies render through `v-html`, which the fixture tree keeps as an attribute.
const shown = (root, marker) => findAll(root, (n) => String(n.attrs?.innerHTML ?? '').includes(marker)).length
const button = (root, match) => findAll(root, (n) => n.tagName === 'BUTTON' && match(n))[0] ?? null
const heading = (root) => { const h = findAll(root, (n) => n.tagName === 'H1')[0]; return h ? textOf(h) : null }
const cmds = (sent) => sent.map((c) => (c.run_id ? `${c.action} ${c.run_id}` : c.action))

async function reconnect(p) {
  p.conn().drop()
  await settle()
  const from = p.conn().sent.length
  p.conn().attach()
  await settle(12)
  return cmds(p.conn().sent.slice(from))
}

for (const engine of Object.keys(ENGINES)) {
  test(`${engine}: a reconnect re-opens the run on screen and a gap backfills it`, T, async () => {
    const marker = `reauth-marker-${engine}`
    const p = await C.mountController(controller, { runId: L, host: host(engine, { [R]: ENGINES[engine].log(marker) }) })
    try {
      // A scanned link lands on its run.
      assert.equal(heading(p.root), `Fixture ${L}`, 'the link run is on screen')
      assert.deepEqual(p.conn().gates, ['history'], 'the first gate replays the link run')

      // Open R from the Inbox prompt's context line.
      dispatch(button(p.root, (n) => n.attrs['aria-label'] === 'All runs'), 'click')
      await settle()
      dispatch(button(p.root, (n) => textOf(n).includes(`Fixture ${R}`)), 'click')
      await settle(12)
      assert.ok(cmds(p.conn().sent).includes(`open_run ${R}`))
      assert.equal(shown(p.root, marker), 1)

      // Reconnect while reading R: R is re-opened, then L let go; the inbox reloads.
      const after = await reconnect(p)
      assert.equal(p.conn().gates.at(-1), 'list', 'the gate does not replay the link run')
      assert.equal(after.filter((c) => c.startsWith('open_run')).length, 1, after.join(', '))
      assert.ok(!after.some((c) => c.startsWith('request_history')), after.join(', '))
      assert.ok(after.includes(`open_run ${R}`), after.join(', '))
      assert.ok(after.indexOf(`open_run ${R}`) < after.indexOf(`close_run ${L}`), after.join(', '))
      assert.ok(!after.includes(`open_run ${L}`), after.join(', '))
      assert.ok(after.includes('list_runs'), after.join(', '))
      assert.equal(shown(p.root, marker), 1, 'the replayed log is not shown twice')

      // A gap backfills R, then reloads the inbox (a Done or a prompt may be in
      // the hole); on the browser, the link's run.
      const gap = async () => {
        const from = p.conn().sent.length
        p.conn().gap()
        await settle()
        return cmds(p.conn().sent.slice(from))
      }
      const onRun = await gap()
      assert.equal(onRun[0], `request_history ${R}`, onRun.join(', '))
      assert.ok(onRun.includes('list_runs'), onRun.join(', '))
      dispatch(button(p.root, (n) => n.attrs['aria-label'] === 'All runs'), 'click')
      await settle()
      assert.equal((await gap())[0], `request_history ${L}`)

      // Reconnect on the browser: nothing opens, L is let go, the inbox reloads.
      const browsing = await reconnect(p)
      assert.equal(p.conn().gates.at(-1), 'list', 'nothing is replayed on the browser')
      assert.ok(!browsing.some((c) => c.startsWith('request_history')), browsing.join(', '))
      assert.ok(!browsing.some((c) => c.startsWith('open_run')), browsing.join(', '))
      assert.ok(browsing.includes(`close_run ${L}`), browsing.join(', '))
      assert.ok(browsing.includes('list_runs'), browsing.join(', '))

      // The link run tapped during a re-dial from the browser: the gate asked for the list and
      // the tap's open_run went nowhere, so the plan opens it.
      p.conn().drop()
      await settle()
      p.conn().sendGate()
      dispatch(button(p.root, (n) => textOf(n).includes('Sessions')), 'click')
      await settle()
      dispatch(button(p.root, (n) => textOf(n).includes(`Fixture ${L}`)), 'click')
      await settle()
      assert.equal(heading(p.root), `Fixture ${L}`)
      const from = p.conn().sent.length
      p.conn().attach()
      await settle(12)
      const tapped = cmds(p.conn().sent.slice(from))
      assert.equal(p.conn().gates.at(-1), 'list')
      assert.ok(tapped.includes(`open_run ${L}`), tapped.join(', '))
      assert.deepEqual(p.errors, [])
    } finally {
      await p.unmount()
    }
  })
}
