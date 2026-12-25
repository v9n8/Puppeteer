// How the sidecar reacts to its codex child failing or taking time to exit.
//
// A child that cannot be started (ENOENT, EACCES) emits 'error' and never
// 'exit' (Node 22), so codex's exit handler in main.mjs never reports how the
// session ended. A write to a codex that already closed its stdin fails with
// EPIPE; without a listener that became an "Uncaught exception" with a stack.

/**
 * Spawn failure → a friendly `_puppeteer_error`, `_puppeteer_closed`, exit 1.
 * EPIPE / EOF on codex's stdin is dropped: codex is gone and its 'exit' reports how.
 * Any other error is thrown, as without these listeners (main.mjs's safety net).
 * @param {import('node:child_process').ChildProcess} child
 * @param {string} command what spawn() was given, for the message
 * @param {(type: string, extra?: object) => void} ctrl
 * @param {(code: number, final?: unknown) => void} exit
 */
export function watchChild(child, command, ctrl, exit) {
  child.on('error', (err) => {
    if (child.pid != null) throw err
    ctrl('_puppeteer_error', { error: `Could not start codex (${err?.code || 'error'}): ${command}` })
    ctrl('_puppeteer_closed', { code: 1, signal: null })
    exit(1, 1)
  })
  child.stdin.on('error', (err) => {
    // Windows reports the same broken pipe as EOF (libuv: ERROR_BROKEN_PIPE → UV_EOF).
    if (err?.code !== 'EPIPE' && err?.code !== 'EOF') throw err
  })
}

/**
 * Resolves true once `child` exited (at once if it already did), false after `ms`.
 * shutdown() exits itself only on false: on exit, codex's exit handler queues
 * `_puppeteer_closed` and exits after it, and an exit call made now (before
 * that line is queued) would end the process first.
 * @param {import('node:child_process').ChildProcess} child
 * @param {number} ms
 * @returns {Promise<boolean>}
 */
export function waitExit(child, ms) {
  if (child.exitCode !== null || child.signalCode !== null) return Promise.resolve(true)
  return new Promise((resolve) => {
    const onExit = () => { clearTimeout(timer); resolve(true) }
    const timer = setTimeout(() => { child.off('exit', onExit); resolve(false) }, ms)
    child.once('exit', onExit)
  })
}
