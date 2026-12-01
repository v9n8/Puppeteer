// Unit tests for lib/listsSync.ts: an MCP server list, the response styles or the
// model catalog loaded in one window re-reads when another window (or the remote)
// changes it.
// Run: node --test src/lib/__tests__/listsSync.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { LISTS_CHANGED, startListsSync } from '../listsSync.ts'

test('listens on the lists event and refreshes on its own kind', async () => {
  let handler
  let refreshed = 0
  await startListsSync(async (name, h) => { assert.equal(name, LISTS_CHANGED); handler = h }, 'mcp_servers', async () => { refreshed++ })
  handler({ payload: { kind: 'mcp_servers' } })
  assert.equal(refreshed, 1)
})

test('a change of another list is ignored', async () => {
  let handler
  let refreshed = 0
  await startListsSync(async (_n, h) => { handler = h }, 'response_styles', async () => { refreshed++ })
  handler({ payload: { kind: 'model_catalog' } })
  handler({ payload: { kind: 'mcp_servers' } })
  assert.equal(refreshed, 0)
})

test('an account change does not reach a list', async () => {
  let handler
  let refreshed = 0
  await startListsSync(async (_n, h) => { handler = h }, 'model_catalog', async () => { refreshed++ })
  handler({ payload: { kind: 'claude' } })
  handler({ payload: { kind: 'model_catalog' } })
  assert.equal(refreshed, 1)
})

// Wiring (the repo has no store-mount tests): each list store listens for its own kind.
test('each list store re-reads on a change of its own kind only', () => {
  const stores = { 'mcpServers.ts': 'mcp_servers', 'responseStyles.ts': 'response_styles', 'modelCatalog.ts': 'model_catalog' }
  for (const [file, kind] of Object.entries(stores)) {
    const src = readFileSync(new URL(`../../stores/${file}`, import.meta.url), 'utf8')
    const kinds = [...src.matchAll(/startListsSync\(listen, '([a-z_]+)'/g)].map((m) => m[1])
    assert.deepEqual(kinds, [kind], file)
  }
})
