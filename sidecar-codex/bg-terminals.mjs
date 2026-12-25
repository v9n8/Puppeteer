// Codex background terminals (codex >= 0.154): shells a turn left running.
// They are sent to the host as the same `background_tasks_changed` line the
// Claude sidecar sends, so the Rust drain keeps the session open while one
// lives and its Stop button (`stop_task`) works for Codex too.
//
// The app-server sends no notification when a terminal starts or ends (none in
// fixtures/*.methods.json), so the list is read at each turn end, then polled
// only while it is not empty.
import { codexCaps, unknownMethod } from './codex-caps.mjs'

export const LIST = 'thread/backgroundTerminals/list'
export const TERMINATE = 'thread/backgroundTerminals/terminate'
const POLL_MS = 5000
// The turn's `result` waits for the list (the drain decides at `result`
// whether to close stdin), but never longer than this.
const TURN_END_CAP_MS = 3000

// Unverified: the field names of a list item and of the terminate params were
// not read from a codex 0.154 schema (the fixtures hold method names only), so
// the likely names are all tried.
const ID_KEYS = ['processId', 'id', 'terminalId']

const text = (v) => (typeof v === 'string' && v ? v : null)

/** The list reply as host tasks; `idKey`/`rawId` stay for the terminate call. */
export function toTasks(result) {
  const items = result?.data ?? result?.terminals ?? result?.backgroundTerminals
  if (!Array.isArray(items)) return []
  return items.flatMap((item) => {
    const idKey = ID_KEYS.find((k) => typeof item?.[k] === 'string' || typeof item?.[k] === 'number')
    if (!idKey) return []
    const rawId = item[idKey]
    const command = Array.isArray(item.command) ? item.command.join(' ') : item.command
    const description = text(command) ?? text(item.commandLine) ?? String(rawId)
    return [{ task_id: String(rawId), task_type: 'terminal', description, idKey, rawId }]
  })
}

/** Unverified (see ID_KEYS): the id goes back under the key the list used. */
export function terminateParams(threadId, entry) {
  return { threadId, [entry.idKey]: entry.rawId }
}

const event = (tasks) => ({
  type: 'system',
  subtype: 'background_tasks_changed',
  tasks: tasks.map(({ task_id, task_type, description }) => ({ task_id, task_type, description })),
})
const sameSet = (a, b) => a.length === b.length &&
  a.every((t, i) => t.task_id === b[i].task_id && t.description === b[i].description)

// Not a `_puppeteer_error`: a failed list must not end the run as failed.
function stderrLog(method, e) {
  process.stderr.write(`[bg-terminals] ${method} failed: ${e?.message || e}\n`)
}

// `env`: PUPPETEER_CODEX_VERSION (the gate) and PUPPETEER_CODEX_BG_POLL_MS (tests).
// `fail` gets a throw of a deferred turn end: it runs from a timer or a promise,
// where no caller's try/catch sees it and it would end the process.
export function createBgTerminals({ request, out, getThreadId, env = process.env, timers = globalThis, logError = stderrLog, fail = (e) => logError('turn end', e) }) {
  const caps = codexCaps(env.PUPPETEER_CODEX_VERSION)
  const pollMs = Number(env.PUPPETEER_CODEX_BG_POLL_MS) || POLL_MS
  let on = caps[LIST] === true && caps[TERMINATE] === true
  let last = []
  let emitted = false
  let timer = null
  let closed = false

  const live = () => on && !closed

  function clearPoll() {
    if (timer !== null) timers.clearTimeout(timer)
    timer = null
  }
  function schedule() {
    clearPoll()
    if (!live() || !last.length) return
    timer = timers.setTimeout(() => { timer = null; refresh() }, pollMs)
    timer?.unref?.()
  }
  // The app-server does not have the methods after all: off for this process,
  // and the host is told no terminal is left so it can close the session.
  function turnOff() {
    on = false
    clearPoll()
    if (emitted && last.length) out(event([]))
    last = []
  }
  // Whether a reply is a result; a failure is logged, an unknown method turns it off.
  function answered(response, method) {
    if (unknownMethod(response, method)) { turnOff(); return false }
    if (response?.error) { logError(method, new Error(response.error.message || JSON.stringify(response.error))); return false }
    return true
  }

  // Reads overlap (the poll, a turn end, Stop): only the newest one's reply is
  // used. An older reply is dropped, and its caller waits for the newest read
  // instead, so a turn end still waits for the current list.
  let seq = 0
  let latest = Promise.resolve()

  async function refresh() {
    const threadId = getThreadId()
    if (!live() || !threadId) return
    latest = read(threadId, ++seq)
    return latest
  }

  async function read(threadId, mine) {
    let response
    try {
      response = await request(LIST, { threadId })
    } catch (e) {
      if (mine !== seq) return latest
      logError(LIST, e)
      return schedule()
    }
    if (mine !== seq) return latest
    if (!live()) return
    if (!answered(response, LIST)) return schedule()
    const next = toTasks(response.result)
    if (!sameSet(last, next) || (!emitted && next.length)) {
      out(event(next))
      emitted = true
    }
    last = next
    schedule()
  }

  return {
    enabled: () => on,
    // Calls `cb` (the turn's result) once the list went out; at once when off,
    // so a codex without the methods ends its turns exactly as before.
    atTurnEnd(cb) {
      if (!live()) return cb()
      let done = false
      const finish = () => {
        if (done) return
        done = true
        timers.clearTimeout(cap)
        try { cb() } catch (e) { fail(e) }
      }
      const cap = timers.setTimeout(finish, TURN_END_CAP_MS)
      refresh().finally(finish)
    },
    refresh,
    // Only a terminal of the last list; then the list is read again.
    async stop(taskId) {
      const entry = last.find((t) => t.task_id === String(taskId))
      const threadId = getThreadId()
      if (!live() || !entry || !threadId) return
      try {
        answered(await request(TERMINATE, terminateParams(threadId, entry)), TERMINATE)
      } catch (e) {
        logError(TERMINATE, e)
      }
      await refresh()
    },
    close() {
      closed = true
      clearPoll()
    },
  }
}
