// Preloaded with `node --import` (after mock-sdk-register.mjs) by
// test-fatal-exit.mjs: makes the sidecar fail the way a bug would.
//
//   FATAL_PAD   — first writes one `{"type":"_test_pad"}` line this many chars
//                 long (more than a pipe buffer holds when the reader is slow).
//   FATAL_KIND  — exception | rejection | both: once index.mjs installed its
//                 handlers and FATAL_DELAY_MS passed, fail that way. Each error's
//                 message is FATAL_SIZE chars (default 1 MB) ending in `<kind>-END`.

const pad = Number(process.env.FATAL_PAD) || 0
if (pad) process.stdout.write(JSON.stringify({ type: '_test_pad', pad: 'p'.repeat(pad) }) + '\n')

const kind = process.env.FATAL_KIND
const size = Number(process.env.FATAL_SIZE) || 1024 * 1024
const big = (name) => new Error(`${'x'.repeat(size)}${name}-END`)

if (kind) {
  const ready = setInterval(() => {
    if (process.listenerCount('uncaughtException') === 0) return
    clearInterval(ready)
    setTimeout(() => {
      if (kind === 'rejection' || kind === 'both') Promise.reject(big('rejection'))
      if (kind === 'exception' || kind === 'both') throw big('exception')
    }, Number(process.env.FATAL_DELAY_MS) || 0)
  }, 10)
}
