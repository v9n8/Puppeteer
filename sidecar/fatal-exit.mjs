// How the sidecar exits on a fatal error, an abort, or a session that will not
// end on its own.
//
// A write to a pipe is asynchronous on macOS and Linux: what Node still queues
// when process.exit() runs is dropped, so a reader slower than the old 50 ms
// delay lost the very `_puppeteer_error` line that says why the run died. On
// Windows the pipe is synchronous, nothing stays queued and the exit is
// immediate, as before.
// Same technique as exitAfterDrain in sidecar-codex/stdout-flow.mjs, copied:
// the sidecars ship as separate packages, so runtime code does not import
// across them. Like it, this adds no 'error' listener (index.mjs decides what
// an EPIPE means) and has a hard limit.

export const EXIT_HARD_TIMEOUT_MS = 5_000

/**
 * `exit(code)` exits once every stream wrote what it holds, or after the hard
 * limit, and only once. The first call fixes the code (a fatal error stays a
 * failure even if an abort or the session's end asks for 0 while it drains); a
 * later call only waits for what it queued too (a second fatal error's line).
 * @returns {(code: number) => void}
 */
export function createExitAfterDrain({
  streams = [process.stdout, process.stderr],
  exit = (c) => process.exit(c),
  hardTimeoutMs = EXIT_HARD_TIMEOUT_MS,
  setTimer = setTimeout,
  clearTimer = clearTimeout,
} = {}) {
  let code = null
  let seq = 0
  let hardTimer = null
  let exited = false
  const finish = () => {
    if (exited) return
    exited = true
    clearTimer(hardTimer)
    exit(code)
  }
  return function exitAfterDrain(c) {
    code ??= c
    const my = ++seq
    hardTimer ??= setTimer(finish, hardTimeoutMs)
    const busy = streams.filter((s) => s.writableLength > 0)
    if (!busy.length) { finish(); return }
    let left = busy.length
    // An empty write calls back once every earlier write completed; 'drain'
    // would miss a small pending write (it fires only after write() returned
    // false). A write error does not exit: the EPIPE handler or the hard limit does.
    for (const s of busy) {
      s.write('', (err) => {
        if (err) return
        if (--left === 0 && my === seq) finish()
      })
    }
  }
}

/** This process's exit: stdout and stderr, `process.exit`. */
export const exitDrained = createExitAfterDrain()
