// CA-24: an image inside a tool result (Read of a PNG, an MCP screenshot) is
// lifted out of the text into `result.images`, both in the old inline base64
// form and in the new form whose bytes sit in the run folder.
// Run: node --test src/lib/__tests__/streamEventsImages.test.mjs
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
const { parseStreamLogWindow } = await import('../streamEvents.ts')
const { entriesToPlainText } = await import('../entriesPlainText.ts')

const PATH = 'images/0123456789abcdef.png'
const fileImage = { type: 'image', source: { type: '_puppeteer_file', path: PATH, media_type: 'image/png' } }
const b64Image = { type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'iVBORw0KGgo=' } }

const toolUse = (id = 't1', name = 'Read', extra = {}) => ({
  type: 'assistant',
  message: { content: [{ type: 'tool_use', id, name, input: { file_path: '/p/a.png' } }] },
  ...extra,
})
const toolResult = (content, id = 't1', extra = {}) => ({
  type: 'user',
  message: { content: [{ type: 'tool_result', tool_use_id: id, content }] },
  ...extra,
})
const parse = (lines) => parseStreamLogWindow(lines.map((l) => JSON.stringify(l))).entries
const toolEntry = (lines) => parse(lines).find((e) => e.kind === 'tool')

test('a file image becomes result.images with its path; no JSON in the text', () => {
  const e = toolEntry([toolUse(), toolResult([fileImage])])
  assert.deepEqual(e.result.images, [{ media_type: 'image/png', path: PATH }])
  assert.equal(e.result.content, '')
})

test('an old inline base64 image becomes result.images with its data; no base64 in the text', () => {
  const e = toolEntry([toolUse(), toolResult([b64Image])])
  assert.deepEqual(e.result.images, [{ media_type: 'image/png', data: 'iVBORw0KGgo=' }])
  assert.equal(e.result.content.includes('base64'), false)
})

test('text + image: the content keeps only the text', () => {
  const e = toolEntry([toolUse(), toolResult([{ type: 'text', text: 'shot taken' }, fileImage])])
  assert.equal(e.result.content, 'shot taken')
  assert.equal(e.result.images.length, 1)
})

test('a result without an image has no images field (shape unchanged)', () => {
  const e = toolEntry([toolUse(), toolResult('plain output')])
  assert.deepEqual(e.result, { content: 'plain output', is_error: false })
})

test('an unknown block type is still shown as JSON (unchanged)', () => {
  const odd = { type: 'document', foo: 1 }
  const e = toolEntry([toolUse(), toolResult([odd])])
  assert.equal(e.result.content, JSON.stringify(odd))
  assert.equal(e.result.images, undefined)
})

test('an image block with an unknown source stays JSON text, not an image', () => {
  const api = { type: 'image', source: { type: 'file', file_id: 'file_01' } }
  const e = toolEntry([toolUse(), toolResult([api])])
  assert.equal(e.result.content, JSON.stringify(api))
  assert.equal(e.result.images, undefined)
})

test('a prompt image (not inside a tool result) is still a user attachment', () => {
  const entries = parse([{ type: 'user', message: { content: [{ type: 'text', text: 'see' }, b64Image] } }])
  const u = entries.find((e) => e.kind === 'user')
  assert.deepEqual(u.images, [{ media_type: 'image/png', data: 'iVBORw0KGgo=' }])
})

test('a subagent tool result keeps its images', () => {
  const e = parse([
    toolUse('t9', 'Read', { parent_tool_use_id: 'agent1' }),
    toolResult([fileImage], 't9', { parent_tool_use_id: 'agent1' }),
  ]).find((x) => x.kind === 'tool' && x.id === 't9')
  assert.deepEqual(e.result.images, [{ media_type: 'image/png', path: PATH }])
})

test('Copy all writes one [image] line per image, never base64', () => {
  const entries = parse([toolUse(), toolResult([{ type: 'text', text: 'two shots' }, b64Image, fileImage])])
  const text = entriesToPlainText(entries)
  assert.equal(text.includes('iVBORw0KGgo='), false)
  assert.equal(text.match(/\[image\]/g)?.length, 2)
  assert.match(text, / {2}→ two shots\n {2}\[image\]\n {2}\[image\]/)
})

test('Copy all of an image-only result starts the line with [image]', () => {
  const text = entriesToPlainText(parse([toolUse(), toolResult([fileImage])]))
  assert.match(text, / {2}→ \[image\]$/)
})
