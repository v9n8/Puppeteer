#!/usr/bin/env node
// Fixture for test-child-errors.mjs: test-fixture-app-server.mjs that takes
// 200 ms to exit on SIGTERM (like a codex finishing its own cleanup), so a
// sidecar that exits right after kill() loses `_puppeteer_closed`.
// With PUPPETEER_FIXTURE_DROP_STDIN=1 it also closes its stdin shortly after
// the first turn/start and exits a while later: the sidecar's next write to it
// fails with EPIPE while the turn is still running.
import { closeSync } from 'node:fs'

process.on('SIGTERM', () => setTimeout(() => process.exit(0), 200))

if (process.env.PUPPETEER_FIXTURE_DROP_STDIN === '1') {
  let seen = ''
  const watch = (chunk) => {
    seen += chunk.toString()
    if (!seen.includes('"turn/start"')) return
    process.stdin.off('data', watch)
    // destroy() alone leaves fd 0 open (Node keeps its stdio fds): close it too.
    setTimeout(() => { process.stdin.destroy(); closeSync(0) }, 50)
    setTimeout(() => process.exit(0), 1_500)
  }
  process.stdin.on('data', watch)
}

await import('./test-fixture-app-server.mjs')
