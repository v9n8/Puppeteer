// Unit tests for lib/accountsSync.ts: an account list loaded in one window
// re-reads when another window (or the remote) changes that kind of account.
// Run: node --test src/lib/__tests__/accountsSync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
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

// Wiring (the repo has no store-mount tests): each account store listens for its own kind.
const storeSource = (file) => readFileSync(new URL(`../../stores/${file}`, import.meta.url), 'utf8')

test('each account store re-reads on a change of its own kind only', () => {
  for (const kind of ['github', 'gitlab', 'aws', 'azure', 'google', 'claude', 'codex']) {
    const src = storeSource(`${kind}Accounts.ts`)
    const calls = src.match(/startAccountsSync\([^)]*\)/g) ?? []
    assert.deepEqual(calls, [`startAccountsSync(listen, '${kind}', fetch)`], `${kind}Accounts.ts`)
  }
})
