// Unit tests for lib/accountsSync.ts: an account list loaded in one window
// re-reads when another window (or the remote) changes that kind of account.
// Run: node --test src/lib/__tests__/accountsSync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { ACCOUNTS_CHANGED, startAccountsSync } from '../accountsSync.ts'

test('a change of the same kind triggers a refresh', async () => {
  let handler
  let refreshed = 0
  await startAccountsSync(async (name, h) => { assert.equal(name, ACCOUNTS_CHANGED); handler = h }, 'github', async () => { refreshed++ })
  handler({ payload: { kind: 'github' } })
  assert.equal(refreshed, 1)
})

test('a change of another kind is ignored', async () => {
  let handler
  let refreshed = 0
  await startAccountsSync(async (_n, h) => { handler = h }, 'github', async () => { refreshed++ })
  handler({ payload: { kind: 'claude' } })
  assert.equal(refreshed, 0)
})

test('a failing refresh does not throw out of the listener', async () => {
  let handler
  const warn = console.warn
  const seen = []
  console.warn = (...a) => seen.push(a)
  try {
    await startAccountsSync(async (_n, h) => { handler = h }, 'aws', async () => { throw new Error('boom') })
    handler({ payload: { kind: 'aws' } })
    await new Promise((r) => setTimeout(r, 0))
  } finally {
    console.warn = warn
  }
  assert.equal(seen.length, 1)
})

test('no event bridge is logged, not thrown', async () => {
  const debug = console.debug
  let n = 0
  console.debug = () => { n++ }
  try {
    await startAccountsSync(async () => { throw new Error('no bridge') }, 'codex', async () => {})
  } finally {
    console.debug = debug
  }
  assert.equal(n, 1)
})
