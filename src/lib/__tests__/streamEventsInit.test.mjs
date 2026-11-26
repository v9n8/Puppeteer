// The `system/init` entry: what the composer reads from it (skills and MCP
// servers for the `@` popup) next to the fields it already carried.
// Run: node --test src/lib/__tests__/streamEventsInit.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { applyStreamEvent, createStreamState, modelFromPreamble } = await import('../streamEvents.ts')

function initEntry(evt) {
  const state = createStreamState()
  applyStreamEvent(state, evt)
  assert.equal(state.entries.length, 1)
  return state.entries[0]
}

test('a Claude init carries its skills and the names of its MCP servers', () => {
  const e = initEntry({
    type: 'system',
    subtype: 'init',
    model: 'claude-opus',
    session_id: 's1',
    skills: ['frontend-design', 'anthropic-skills:docx'],
    mcp_servers: [{ name: 'conductor', status: 'connected' }, { name: 'puppeteer', status: 'failed', source: 'project' }],
  })
  assert.equal(e.kind, 'system')
  assert.deepEqual(e.skills, ['frontend-design', 'anthropic-skills:docx'])
  assert.deepEqual(e.mcpServers, ['conductor', 'puppeteer'])
  assert.equal(e.model, 'claude-opus')
})

test('an init without the fields (Codex) leaves them undefined', () => {
  const e = initEntry({ type: 'system', subtype: 'init', session_id: 'fixture-thread', model: 'gpt-5', cwd: '/w', tools: ['Bash'] })
  assert.equal(e.skills, undefined)
  assert.equal(e.mcpServers, undefined)
})

test('junk inside the lists is dropped', () => {
  const e = initEntry({
    type: 'system',
    subtype: 'init',
    skills: [1, 'a', null],
    mcp_servers: [{}, { name: 'x' }, 'y', { name: 2 }],
  })
  assert.deepEqual(e.skills, ['a'])
  assert.deepEqual(e.mcpServers, ['x'])
})

test('modelFromPreamble still reads the model off an init line', () => {
  const line = JSON.stringify({ type: 'system', subtype: 'init', model: 'claude-sonnet', skills: ['a'], mcp_servers: [] })
  assert.equal(modelFromPreamble(line), 'claude-sonnet')
})
