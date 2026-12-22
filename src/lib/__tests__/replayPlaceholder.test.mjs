// The phone's history replay (src-tauri/src/remote/replay_slim.rs) swaps inline
// images for a text block and cuts long strings. These lines, shaped as the
// Host sends them for Claude and Codex runs, must still render as plain text.
// Run: node --test src/lib/__tests__/replayPlaceholder.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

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
const { parseStreamLog } = await import('../streamEvents.ts')

const PLACEHOLDER = '[image omitted on remote]'
const placeholder = { text: PLACEHOLDER, type: 'text' }
// As the Controller parses a replay (src/controller/runStore.ts).
const parse = (lines) => parseStreamLog(lines.map((l) => JSON.stringify(l)).join('\n')).entries

test('a prompt image replaced on replay shows as the placeholder text (both engines)', () => {
  const [entry] = parse([
    { message: { content: [{ text: 'look', type: 'text' }, placeholder], role: 'user' }, type: 'user' },
  ])
  assert.equal(entry.kind, 'user')
  assert.equal(entry.text, `look\n${PLACEHOLDER}`)
  assert.equal(entry.images, undefined)
})

test('a Codex MCP screenshot replaced on replay shows as result text, no images', () => {
  const entries = parse([
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 'call_9', name: 'mcp__playwright__browser_take_screenshot', input: {} }] } },
    {
      message: {
        content: [{ content: [{ text: 'Screenshot taken', type: 'text' }, placeholder], is_error: false, tool_use_id: 'call_9', type: 'tool_result' }],
        role: 'user',
      },
      type: 'user',
    },
  ])
  const tool = entries.find((e) => e.kind === 'tool')
  assert.ok(tool.result.content.includes('Screenshot taken'))
  assert.ok(tool.result.content.includes(PLACEHOLDER))
  assert.equal(tool.result.images, undefined)
})

test('a cut tool output keeps its truncation marker as text', () => {
  const output = `${'x'.repeat(100)}…[truncated 12345 bytes]`
  const entries = parse([
    { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 't1', name: 'Bash', input: { command: 'ls' } }] } },
    { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't1', content: output, is_error: false }] } },
  ])
  const tool = entries.find((e) => e.kind === 'tool')
  assert.equal(tool.result.content, output)
})
