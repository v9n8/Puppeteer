// How long an RPC to codex waits for its reply, and what a reply that comes
// after that does.
//
// - Paused time does not count. When Puppeteer reads the sidecar slowly,
//   stdout-flow.mjs pauses codex's stdout, and RPC replies share that pipe: a
//   reply may be waiting behind the pause while the clock runs.
// - A turn/start (or review/start, which starts a turn too) that timed out
//   was reported as failed and the next prompt may already run. If codex
//   still starts that turn (a "ghost"), it gets a turn/interrupt, and its
//   notifications are dropped: they would stream into the run, and its
//   turn/completed could end the next turn.

// Same rule as context-usage.mjs: the turn id a notification names.
const turnOf = (p) => p?.turn?.id ?? p?.turnId ?? p?.turn_id ?? null
// Requests whose reply names the turn they started. Not thread/compact/start:
// 0.154 replies {} to it, so a late one names no turn to interrupt.
const STARTS = new Set(['turn/start', 'review/start'])

/**
 * @param {{ paused: () => boolean, pausedMs: () => number, whenFlowing: (cb: () => void) => void }} flow
 * @param {(method: string, params: object) => Promise<any>} request
 * @param {(text: string, level?: string) => void} note
 * @param {() => string | null} thread the session's thread id (read when needed)
 * @param {Record<string, number>} timeouts ms per method (60 s for any other);
 *   main.mjs keeps the table: only it may name the thread-opening methods
 *   (test-mcp-unmanaged.mjs)
 * @param {Record<string, string | undefined>} env PUPPETEER_CODEX_RPC_TIMEOUT_SCALE shrinks them for tests
 */
export function createLateTurns(flow, request, note, thread, timeouts, env) {
  const scale = Number(env.PUPPETEER_CODEX_RPC_TIMEOUT_SCALE) > 0 ? Number(env.PUPPETEER_CODEX_RPC_TIMEOUT_SCALE) : 1
  // Ids of STARTS requests that timed out and got no reply yet.
  const lateStarts = new Set()
  // Turns we abandoned. Kept for the session: a ghost can complete twice (on
  // its own, then after our interrupt), and neither may end a turn.
  const ghosts = new Set()

  const warn = (m) => note(`⚠ Abandoned turn not interrupted: ${m}`, 'warn')
  function abandon(turnId) {
    if (!turnId || ghosts.has(turnId)) return
    // Before the request: the ghost's next lines, often in the same read, are dropped.
    ghosts.add(turnId)
    // Only logged: the session goes on whatever codex answers.
    request('turn/interrupt', { threadId: thread(), turnId }).then(
      (r) => { if (r?.error) warn(r.error.message || JSON.stringify(r.error)) },
      (e) => warn(e?.message || e),
    )
  }

  const timeoutMs = (method) => Math.round((timeouts[method] ?? 60_000) * scale)

  return {
    timeoutMs,
    /**
     * Start the timeout of waiter `w` ({ resolve, reject, … }) for request `id`.
     * `fail(seconds)` runs once the unpaused time is used up. `w.resolve` /
     * `w.reject` are wrapped so a later tick is a no-op, and `w.timer` stays the
     * live timer, so the caller's clearTimeout(w.timer) still cancels it.
     */
    arm(w, id, method, fail) {
      const ms = timeoutMs(method)
      let done = false
      for (const k of ['resolve', 'reject']) {
        const settle = w[k]
        w[k] = (v) => { done = true; settle(v) }
      }
      const from = Date.now()
      const pausedBefore = flow.pausedMs()
      const tick = () => {
        if (done) return
        if (flow.paused()) { flow.whenFlowing(tick); return }
        const left = ms - (Date.now() - from - (flow.pausedMs() - pausedBefore))
        if (left > 0) { w.timer = setTimeout(tick, left); return }
        if (STARTS.has(method)) lateStarts.add(id)
        fail(ms / 1000)
      }
      w.timer = setTimeout(tick, ms)
      return w
    },
    // A reply nobody waits for: a late turn/start or review/start reply names
    // a turn codex started after all. An error reply started nothing.
    reply(msg) {
      if (lateStarts.delete(msg.id)) abandon(msg.result?.turn?.id)
    },
    /**
     * Whether notification `msg` belongs to an abandoned turn (then it is not
     * handled). Own-thread turn/started while no turn is active and a
     * start timed out: that late turn's reply has not come yet.
     */
    drop(msg, turnActive) {
      const p = msg.params || {}
      const id = turnOf(p)
      const own = (p.threadId ?? p.thread_id ?? thread()) === thread()
      if (msg.method === 'turn/started' && own && !turnActive && lateStarts.size) abandon(id)
      return id != null && ghosts.has(id)
    },
  }
}
