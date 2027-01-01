// A reconcile pass records the last scan of every ready managed account before
// `reserve` can drop an entry whose sign-in check said "signed out"
// (src-tauri/src/commands/models/catalog.rs, `pass`). Recorded later, a scan
// saved before the record existed would be lost on that account's first sign-out.
// The pass needs an AppHandle, so its order is checked in the source.
// Run: node --test src/lib/__tests__/knownIdsBackfillOrder.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const CATALOG = readFileSync(new URL('../../../src-tauri/src/commands/models/catalog.rs', import.meta.url), 'utf8')

/** The body of a top-level Rust fn: from its signature to the first `}` at column 0. */
const fnBody = (src, head) => {
  const start = src.indexOf(head)
  assert.ok(start >= 0, `${head} not found`)
  const end = src.indexOf('\n}\n', start)
  assert.ok(end > start, `end of ${head} not found`)
  return src.slice(start, end)
}

test('pass records known ids under the lock, from every ready source, before reserve drops entries', () => {
  const pass = fnBody(CATALOG, 'async fn pass(')
  const at = (needle) => {
    const i = pass.indexOf(needle)
    assert.ok(i >= 0, `${needle} not in pass`)
    return i
  }
  const order = [
    at('let guard = LOCK.lock().await;'),
    at('let (active, current) = profiles(db, engine).await?;'),
    at('backfill_known(db, engine, &current)'),
    at('for source in current {'),
    at('reserve(db, engine, available, &unchecked,'),
    at('drop(guard);'),
  ]
  assert.deepEqual([...order].sort((a, b) => a - b), order)
})
