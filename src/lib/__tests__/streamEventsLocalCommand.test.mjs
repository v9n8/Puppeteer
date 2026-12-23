// Unit tests for a local slash command sent from Puppeteer (`/usage`, `/model`)
// in lib/streamEvents.ts (lib/localCommandOutput): the CLI answers with a
// synthetic assistant message carrying `local_command_run` and/or
// `local_command_source`; it shows as a command mark, not a model answer, and
// the turn's `result` does not repeat it. Fixtures are hand-built.
// Run: node --test src/lib/__tests__/streamEventsLocalCommand.test.mjs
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
const { applyStreamEvent, createStreamState } = await import('../streamEvents.ts')

const user = (text) => ({ type: 'user', message: { role: 'user', content: text } })
const synthetic = (text, extra = {}) => ({
  type: 'assistant',
  parent_tool_use_id: null,
  session_id: 'fixture',
  message: { id: 'msg_fixture', model: '<synthetic>', role: 'assistant', content: [{ type: 'text', text }] },
  ...extra,
})
const run = (command) => ({ local_command_run: { command, args: '' } })
const source = (text, tag = 'stdout') => ({ local_command_source: `<local-command-${tag}>${text}</local-command-${tag}>` })
const result = (text, local) => ({
  type: 'result', subtype: 'success', is_error: false, num_turns: 0, duration_api_ms: 0, result: text,
  ...(local === undefined ? {} : { local_command: local }),
})
const use = (id, name) => ({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input: {} }] } })

function apply(events) {
  const state = createStreamState()
  for (const e of events) applyStreamEvent(state, e)
  return state.entries
}

test('a local command answer becomes a nameless command entry and its result carries no text', () => {
  const out = 'Set model to Opus 5.5'
  const entries = apply([user('/model'), synthetic(out, { ...run('model'), ...source(out) }), result(out, 'model')])
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'command', 'result'])
  assert.deepEqual(entries[1], { kind: 'command', name: '', stdout: out })
  assert.equal(entries[2].text, '')
})

test('a streamed text partial before the answer is replaced in place by the command entry', () => {
  const out = 'Set model to Opus 5.5'
  const partial = (event) => ({ type: 'stream_event', parent_tool_use_id: null, event })
  const entries = apply([
    user('/model'),
    partial({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }),
    partial({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: out } }),
    synthetic(out, { ...run('model'), ...source(out) }),
  ])
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'command'])
  assert.equal(entries[1].stdout, out)
})

test('leading spaces of each line are kept; only blank lines at the ends go', () => {
  const entries = apply([synthetic('x', { ...run('usage'), ...source('\n  60%  a\n  40%  b\n') })])
  assert.equal(entries[0].stdout, '  60%  a\n  40%  b')
})

test('stderr output is a command entry too', () => {
  const entries = apply([synthetic('Unknown option', { ...run('model'), ...source('Unknown option', 'stderr') })])
  assert.deepEqual(entries, [{ kind: 'command', name: '', stdout: 'Unknown option' }])
})

test('either field alone marks a local command; without the tag the text comes from the content', () => {
  assert.deepEqual(apply([synthetic('only source', source('only source'))]), [{ kind: 'command', name: '', stdout: 'only source' }])
  assert.deepEqual(apply([synthetic('only run', run('usage'))]), [{ kind: 'command', name: '', stdout: 'only run' }])
})

test('ANSI codes are stripped from the output', () => {
  const out = 'Kept model as \u001b[1mOpus 5.5\u001b[22m'
  const entries = apply([synthetic(out, { ...run('model'), ...source(out) })])
  assert.equal(entries[0].stdout, 'Kept model as Opus 5.5')
})

test('a synthetic message without the fields (an API error) stays a text answer', () => {
  const err = 'API Error: fixture'
  const entries = apply([user('/g-dev task'), synthetic(err), result(err)])
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'text', 'result'])
  assert.equal(entries[1].text, err)
  assert.equal(entries[2].text, '')
})

test('a sub-agent message with the fields keeps the sub-agent text path', () => {
  const out = 'not the user command'
  const entries = apply([use('a1', 'Agent'), synthetic(out, { ...run('model'), ...source(out), parent_tool_use_id: 'a1' })])
  assert.equal(entries.filter((e) => e.kind === 'command').length, 0)
  const text = entries.find((e) => e.kind === 'text')
  assert.equal(text.text, out)
  assert.equal(text.sub, true)
  assert.equal(text.parent, 'a1')
})

test('an empty local command output adds no entry', () => {
  assert.deepEqual(apply([synthetic('', { ...run('model'), ...source('') })]), [])
})
