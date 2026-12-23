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

// Claude re-sends its init every turn, Codex on every restart: a banner that
// repeats the one before it is folded away, but its entry stays for the palette.
const { entryFolded } = await import('../streamEntryMemo.ts')
const { slashCommandsFromEvent } = await import('../codexSlash.ts')

const claudeInit = (model, tools = ['Bash', 'Read'], cwd = '/w') =>
  ({ type: 'system', subtype: 'init', session_id: 's', model, cwd, tools, slash_commands: ['compact', 'usage'] })
const codexMeta = (names) => names.map((name) => ({ name, source: 'builtin' }))
const codexInit = (model = 'gpt-5') => ({
  type: 'system', subtype: 'init', session_id: 't', model, cwd: '/w', tools: ['Bash', 'Edit'],
  slash_commands: ['compact', 'review'], slash_command_meta: codexMeta(['compact', 'review']),
})
const prompt = (text) => ({ type: 'user', message: { role: 'user', content: text } })

function systems(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  const view = { entries: state.entries, subagents: { grouped: new Set() }, activity: { memberOf: new Map() }, blockOpen: [] }
  const idx = state.entries.flatMap((e, i) => (e.kind === 'system' ? [i] : []))
  return { entries: idx.map((i) => state.entries[i]), folded: idx.map((i) => entryFolded(view, i)) }
}

test('a Claude init repeating the one before is flagged and folded; a changed model shows again', () => {
  const { entries, folded } = systems([claudeInit('opus'), prompt('a'), claudeInit('opus'), prompt('b'), claudeInit('sonnet')])
  assert.equal(entries.length, 3)
  assert.deepEqual(entries.map((e) => e.repeat), [undefined, true, undefined])
  assert.deepEqual(folded, [false, true, false])
  assert.deepEqual(entries[2].slashCommands, ['compact', 'usage'])
})

test('a changed cwd or tool count keeps the banner', () => {
  const cwd = systems([claudeInit('opus'), claudeInit('opus', ['Bash', 'Read'], '/other')])
  assert.deepEqual(cwd.entries.map((e) => e.repeat), [undefined, undefined])
  const tools = systems([claudeInit('opus'), claudeInit('opus', ['Bash'])])
  assert.deepEqual(tools.entries.map((e) => e.repeat), [undefined, undefined])
})

test('a Codex re-init is folded; its slash list refresh adds no entry and still carries the list', () => {
  const list = { type: 'system', subtype: 'slash_commands', slash_commands: ['compact', 'review', 'tidy'], slash_command_meta: codexMeta(['compact', 'review', 'tidy']) }
  const { entries, folded } = systems([codexInit(), list, codexInit()])
  assert.equal(entries.length, 2)
  assert.deepEqual(entries.map((e) => e.repeat), [undefined, true])
  assert.deepEqual(folded, [false, true])
  assert.deepEqual(slashCommandsFromEvent(list).map((c) => c.name), ['compact', 'review', 'tidy'])
})
