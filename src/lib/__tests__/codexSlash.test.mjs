// The Codex `/` list with sources (lib/codexSlash.ts): palette rows and marks,
// the stream entry it rides on, and the Controller's list from the same events.
// Run: node --test src/lib/__tests__/codexSlash.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import {
  draftCodexSlashMeta, metaSlashRows, parseSlashMeta, isSlashListEvent, slashCommandsFromEvent, slashCommandsFromLog,
  withSideChatMeta,
} from '../codexSlash.ts'
import { visibleSlashCommands } from '../cliSlashHidden.ts'

// streamEvents.ts imports siblings without an extension (Vite style).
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
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

const meta = [
  { name: 'compact', source: 'builtin' },
  { name: 'review', source: 'builtin' },
  { name: 'tidy', source: 'global', description: 'Tidy up' },
  { name: 'ship', source: 'project' },
  { name: 'linear', source: 'plugin' },
  { name: 'fix', source: 'prompt', description: 'Fix a bug', argumentHint: '[issue]' },
  { name: 'tidy', source: 'prompt', description: 'Prompt tidy' },
]
const codexInit = { type: 'system', subtype: 'init', session_id: 't', slash_commands: meta.map((m) => m.name), slash_command_meta: meta }

test('a new Codex composer uses the chosen Global files and disambiguates a skill from a prompt', () => {
  const files = [
    { kind: 'skill', name: 'ship' },
    { kind: 'command', name: 'ship' },
    { kind: 'skill', name: 'off', warning: 'disabled' },
    { kind: 'command', name: 'init' },
  ]
  assert.deepEqual(draftCodexSlashMeta(files).map(({ name, source }) => `${name}:${source}`),
    ['compact:builtin', 'review:builtin', 'skill:ship:global', 'ship:prompt'])
})

test('a new Codex composer hides prompts named like a command the sidecar answers itself', () => {
  const files = [
    { kind: 'command', name: 'model' },
    { kind: 'command', name: 'usage' },
    { kind: 'command', name: 'effort' },
    { kind: 'skill', name: 'effort' },
    { kind: 'command', name: 'a' },
  ]
  assert.deepEqual(draftCodexSlashMeta(files).map(({ name, source }) => `${name}:${source}`),
    ['compact:builtin', 'review:builtin', 'skill:effort:global', 'a:prompt'])
})

test('each source gets its mark; built-ins and project items none', () => {
  const rows = metaSlashRows(meta, '')
  assert.deepEqual(rows.map((r) => `${r.name}:${r.badge}`), [
    'compact:null', 'review:null', 'tidy:global', 'tidy:prompt', 'ship:null', 'linear:plugin', 'fix:prompt',
  ])
  assert.equal(rows.find((r) => r.name === 'fix').tip, 'Fix a bug\n[issue]')
  assert.equal(rows[0].tip, '')
})

test('the query filters and ranks as the palette does, keeping both rows of a shared name', () => {
  assert.deepEqual(metaSlashRows(meta, 'ti').map((r) => `${r.name}:${r.badge}`), ['tidy:global', 'tidy:prompt'])
  assert.deepEqual(metaSlashRows(meta, 'zzz'), [])
})

test('parseSlashMeta keeps well-formed entries; a Claude init has none', () => {
  const parsed = parseSlashMeta({ slash_command_meta: [{ name: 'a', source: 'prompt' }, { name: '', source: 'prompt' }, { name: 'b', source: 'other' }, null, 'x', { name: 'c', source: 'global', description: 3 }] })
  assert.deepEqual(parsed, [{ name: 'a', source: 'prompt', description: undefined, argumentHint: undefined }, { name: 'c', source: 'global', description: undefined, argumentHint: undefined }])
  assert.equal(parseSlashMeta({ type: 'system', subtype: 'init', slash_commands: ['compact', 'clear'] }), undefined)
})

test('a list event is system.init or system/slash_commands', () => {
  assert.ok(isSlashListEvent(codexInit))
  assert.ok(isSlashListEvent({ type: 'system', subtype: 'slash_commands' }))
  assert.ok(!isSlashListEvent({ type: 'system', subtype: 'status' }))
  assert.ok(!isSlashListEvent(null))
})

test('the init entry carries the meta; a list refresh adds no transcript entry', () => {
  const state = createStreamState()
  applyStreamEvent(state, codexInit)
  applyStreamEvent(state, { type: 'system', subtype: 'slash_commands', slash_commands: ['compact'], slash_command_meta: [{ name: 'compact', source: 'builtin' }] })
  assert.equal(state.entries.length, 1)
  assert.deepEqual(state.entries[0].slashMeta.map((m) => m.name), meta.map((m) => m.name))
  const claude = createStreamState()
  applyStreamEvent(claude, { type: 'system', subtype: 'init', slash_commands: ['compact'] })
  assert.equal(claude.entries[0].slashMeta, undefined)
})

test('the Controller list of a Codex run is the desktop list, with descriptions', () => {
  const list = slashCommandsFromEvent(codexInit)
  // Same entries as the desktop palette's rows (the palette groups a shared name).
  assert.deepEqual(list.map((c) => c.name).sort(), metaSlashRows(meta, '').map((r) => r.name).sort())
  assert.deepEqual(list.map((c) => c.name), codexInit.slash_commands)
  assert.equal(list.find((c) => c.name === 'fix').description, 'Fix a bug')
  // A Claude init (no sources): its own names, so the Controller drops the Host's baseline list.
  assert.deepEqual(slashCommandsFromEvent({ type: 'system', subtype: 'init', slash_commands: ['compact'] }), [{ name: 'compact', description: null }])
  assert.equal(slashCommandsFromEvent({ type: 'system', subtype: 'init' }), undefined)
  assert.equal(slashCommandsFromEvent({ type: 'assistant' }), undefined)
})

test('the Controller list of a Claude run is its init names: order kept, repeats, blanks and non-strings dropped', () => {
  const init = { type: 'system', subtype: 'init', slash_commands: ['compact', 'g-dev', 'compact', '', 7] }
  assert.deepEqual(slashCommandsFromEvent(init), [{ name: 'compact', description: null }, { name: 'g-dev', description: null }])
  // A later list refresh without sources is read the same way.
  assert.deepEqual(slashCommandsFromEvent({ type: 'system', subtype: 'slash_commands', slash_commands: ['usage', 'g-dev'] }),
    [{ name: 'usage', description: null }, { name: 'g-dev', description: null }])
  // A list that is not an array is no list: the run keeps the one it had.
  assert.equal(slashCommandsFromEvent({ type: 'system', subtype: 'init', slash_commands: 'compact' }), undefined)
})

// A reopened run's list comes from its replayed log: the last line that carries one.
const log = (...events) => events.map((e) => (typeof e === 'string' ? e : JSON.stringify(e)))
const claudeInit = (names) => ({ type: 'system', subtype: 'init', model: 'claude-x', slash_commands: names })
const reply = { type: 'assistant', message: { content: [{ type: 'text', text: 'ok' }] } }
const done = { type: 'result', subtype: 'success', usage: { input_tokens: 1, output_tokens: 1 } }

test('a Claude log gives the last init\'s names, deduped in order', () => {
  const lines = log(claudeInit(['compact', 'old-skill']), reply, done, claudeInit(['compact', 'g-dev', 'compact', 'code-review']), reply, done)
  assert.deepEqual(slashCommandsFromLog(lines),
    [{ name: 'compact', description: null }, { name: 'g-dev', description: null }, { name: 'code-review', description: null }])
})

test('a Codex log gives the refresh after the init, with descriptions', () => {
  const refresh = { type: 'system', subtype: 'slash_commands', slash_commands: ['compact', 'ship'],
    slash_command_meta: [{ name: 'compact', source: 'builtin' }, { name: 'ship', source: 'global', description: 'Ship it' }] }
  assert.deepEqual(slashCommandsFromLog(log(codexInit, reply, refresh, done)),
    [{ name: 'compact', description: null }, { name: 'ship', description: 'Ship it' }])
})

test('a log without a list event gives no list; bad lines are skipped', () => {
  assert.equal(slashCommandsFromLog(log('', 'not json', '[stderr] boom', '{bad', { type: 'assistant' })), undefined)
  assert.equal(slashCommandsFromLog([]), undefined)
  // A malformed line after a valid init does not hide it.
  assert.deepEqual(slashCommandsFromLog(log(claudeInit(['compact']), '{bad')), [{ name: 'compact', description: null }])
  // A last init with an unusable list leaves the previous one, as live.
  assert.deepEqual(slashCommandsFromLog(log(claudeInit(['g-dev']), { type: 'system', subtype: 'init', slash_commands: 'compact' })),
    [{ name: 'g-dev', description: null }])
})

test('an engine switch takes the last phase\'s list', () => {
  assert.deepEqual(slashCommandsFromLog(log(codexInit, reply, claudeInit(['compact', 'g-dev']))),
    [{ name: 'compact', description: null }, { name: 'g-dev', description: null }])
})

test('a last Claude init with an empty list gives an empty list, not "no list"', () => {
  assert.deepEqual(slashCommandsFromLog(log(codexInit, claudeInit([]))), [])
})

test('the Controller palette hides the terminal-only Claude commands of a real init list', () => {
  const init = { type: 'system', subtype: 'init', slash_commands: ['compact', 'color', 'model', 'config', '__remote-workflow', 'effort', 'g-dev', 'mcp'] }
  const names = visibleSlashCommands(slashCommandsFromEvent(init).map((c) => c.name), 'claude', new Set())
  assert.deepEqual(names, ['compact', 'model', 'effort', 'g-dev'])
})

// `/btw` is answered by Puppeteer (the side chat), never by a prompt or skill of that name.
test('a new Codex composer reserves btw: the skill gets its prefix, the prompt is hidden', () => {
  const files = [{ kind: 'skill', name: 'btw' }, { kind: 'command', name: 'btw' }]
  assert.deepEqual(draftCodexSlashMeta(files).map(({ name, source }) => `${name}:${source}`),
    ['compact:builtin', 'review:builtin', 'skill:btw:global'])
})

// Codex has no /status, /diff, /mcp, /help, /new: the composer answers them with a notice.
test('a new Codex composer reserves the notice-only names too', () => {
  const files = ['status', 'diff', 'mcp', 'help', 'new'].flatMap((name) => [{ kind: 'skill', name }, { kind: 'command', name }])
  assert.deepEqual(draftCodexSlashMeta(files).map(({ name }) => name),
    ['compact', 'review', 'skill:status', 'skill:diff', 'skill:mcp', 'skill:help', 'skill:new'])
})

test('withSideChatMeta: btw added once as a built-in row (no mark)', () => {
  const rows = withSideChatMeta(meta)
  assert.deepEqual(rows.slice(0, meta.length), meta)
  assert.deepEqual(rows.at(-1), { name: 'btw', source: 'builtin' })
  assert.equal(metaSlashRows(rows, 'btw')[0].badge, null)
  const twice = withSideChatMeta(rows)
  assert.equal(twice.filter((m) => m.name === 'btw').length, 1)
})

test('withSideChatMeta: no btw row in a session pop-out window', () => {
  assert.deepEqual(withSideChatMeta(meta, true), meta)
})
