// Unit tests for lib/sessionMentions.ts (`@session` mentions in the composer).
// Run: node --test src/lib/__tests__/sessionMentions.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  projectSessions, matchSessionMentions, sessionToken, sessionOf, findSessionRefs,
  sessionReferenceBlock, sessionReferenceBlocks, sessionReadBlocked, sideChatReferenceBlock, shortIds,
  SESSION_MENTION_LIMIT, SESSION_SHORT_MIN,
} from '../sessionMentions.ts'

const run = (id, extra = {}) => ({
  id, project_id: 'p1', title: `Title ${id}`, pinned: false, conductor_run_id: null, archived_at: null,
  created_at: '2026-12-01T00:00:00Z', started_at: null, finished_at: null, last_activity_at: null, ...extra,
})
const ids = (list) => list.map((s) => s.id)

test('projectSessions: same project only, not itself, not a worker; archived stays', () => {
  const runs = [
    run('aaaaaaaa-1111'),
    run('bbbbbbbb-2222', { project_id: 'p2' }),
    run('cccccccc-3333'),
    run('dddddddd-4444', { conductor_run_id: 'aaaaaaaa-1111' }),
    run('eeeeeeee-5555', { archived_at: '2026-12-02T00:00:00Z' }),
  ]
  const list = projectSessions(runs, 'p1', 'cccccccc-3333')
  assert.deepEqual(ids(list).sort(), ['aaaaaaaa-1111', 'eeeeeeee-5555'])
  assert.equal(list.find((s) => s.id === 'eeeeeeee-5555').archived, true)
  assert.equal(list.find((s) => s.id === 'aaaaaaaa-1111').archived, false)
})

test('projectSessions: newest activity first, as the palette sorts', () => {
  const runs = [
    run('old00000', { created_at: '2026-12-01T00:00:00Z' }),
    run('new00000', { created_at: '2026-12-01T00:00:00Z', last_activity_at: '2026-12-05T00:00:00Z' }),
    run('mid00000', { created_at: '2026-12-01T00:00:00Z', finished_at: '2026-12-03T00:00:00Z' }),
  ]
  assert.deepEqual(ids(projectSessions(runs, 'p1', null)), ['new00000', 'mid00000', 'old00000'])
})

test('projectSessions: the short id is at least 8 chars and unique in the list', () => {
  const list = projectSessions([
    run('abcdefgh-0001', { last_activity_at: '2026-12-03T00:00:00Z' }),
    run('abcdefgh-0002', { last_activity_at: '2026-12-02T00:00:00Z' }),
    run('zyxwvuts-0003', { last_activity_at: '2026-12-01T00:00:00Z' }),
    run('short'),
  ], 'p1', null)
  const short = Object.fromEntries(list.map((s) => [s.id, s.short]))
  assert.equal(SESSION_SHORT_MIN, 8)
  assert.equal(short['zyxwvuts-0003'], 'zyxwvuts')
  assert.equal(short['abcdefgh-0001'], 'abcdefgh-0001')
  assert.equal(short['abcdefgh-0002'], 'abcdefgh-0002')
  assert.equal(short.short, 'short')
})

test('matchSessionMentions: empty query takes the first LIMIT; title (any case) or id start', () => {
  const many = Array.from({ length: 12 }, (_, i) => run(`id${String(i).padStart(6, '0')}`))
  const list = projectSessions(many, 'p1', null)
  assert.equal(SESSION_MENTION_LIMIT, 8)
  assert.equal(matchSessionMentions(list, '').length, 8)
  const named = projectSessions([
    run('11111111-a', { title: 'Fix the Login bug' }),
    run('22222222-b', { title: null }),
    run('33333333-c', { title: 'Other' }),
  ], 'p1', null)
  assert.deepEqual(ids(matchSessionMentions(named, 'login')), ['11111111-a'])
  assert.deepEqual(ids(matchSessionMentions(named, 'LOGIN')), ['11111111-a'])
  // an untitled session is found by its id
  assert.deepEqual(ids(matchSessionMentions(named, '2222')), ['22222222-b'])
  // the `session:` the token starts with is not part of the query
  assert.deepEqual(ids(matchSessionMentions(named, 'session:3333')), ['33333333-c'])
  assert.deepEqual(matchSessionMentions(named, 'nothing'), [])
})

test('sessionToken: `@session:<short>` with no whitespace', () => {
  const [s] = projectSessions([run('abcdef12-3456-7890', { title: 'Has spaces in title' })], 'p1', null)
  assert.equal(sessionToken(s), '@session:abcdef12')
  assert.doesNotMatch(sessionToken(s), /\s/)
})

const LIST = projectSessions([
  run('abcdefgh-0001', { title: 'First' }),
  run('abcdefgh-0002', { title: 'Second' }),
  run('zyxwvuts-0003', { title: null }),
], 'p1', null)

test('sessionOf: exact id or a prefix of one session; ambiguous, unknown, short or malformed is null', () => {
  assert.equal(sessionOf('session:zyxwvuts', LIST)?.id, 'zyxwvuts-0003')
  assert.equal(sessionOf('session:zyxwvuts-0003', LIST)?.id, 'zyxwvuts-0003')
  assert.equal(sessionOf('session:abcdefgh-0002', LIST)?.id, 'abcdefgh-0002')
  assert.equal(sessionOf('session:abcdefgh', LIST), null) // two sessions start so
  assert.equal(sessionOf('session:99999999', LIST), null)
  assert.equal(sessionOf('session:zyxw', LIST), null) // under 8 chars
  assert.equal(sessionOf('zyxwvuts', LIST), null)
  assert.equal(sessionOf('session:zyxwvuts!x', LIST), null)
})

test('findSessionRefs: each session once, first seen, sentence punctuation cut', () => {
  const text = 'see @session:zyxwvuts. and @session:abcdefgh-0001, again @session:zyxwvuts-0003 and @session:nope1234'
  assert.deepEqual(ids(findSessionRefs(text, LIST)), ['zyxwvuts-0003', 'abcdefgh-0001'])
  assert.deepEqual(findSessionRefs('session:zyxwvuts without @', LIST), [])
})

test('sessionReferenceBlock: full id, title or untitled, the tail hint, no transcript', () => {
  const block = sessionReferenceBlock(findSessionRefs('@session:zyxwvuts @session:abcdefgh-0001', LIST))
  assert.equal(block, [
    'Referenced sessions — read each with the puppeteer MCP tool `session_read` (run_id, tail: true):',
    '- «untitled session» (run id zyxwvuts-0003)',
    '- «First» (run id abcdefgh-0001)',
  ].join('\n'))
  assert.equal(sessionReferenceBlock([]), null)
  const [multi] = projectSessions([run('mmmmmmmm-1', { title: 'line one\nline two  ' })], 'p1', null)
  assert.match(sessionReferenceBlock([multi]), /«line one line two»/)
})

test('sessionReferenceBlocks: [] when the text names no session', () => {
  assert.deepEqual(sessionReferenceBlocks('plain text @src/a.ts', LIST), [])
  assert.deepEqual(sessionReferenceBlocks('@session:zyxwvuts', []), [])
  assert.equal(sessionReferenceBlocks('@session:zyxwvuts', LIST).length, 1)
})

test('sessionReferenceBlocks: a side chat gets its own block; the sessions block is unchanged', () => {
  const side = { id: 'sidechat-0009', short: 'sidechat', title: 'Why  is it\nslow?', archived: false, sideOf: 'main-run' }
  const list = [...LIST, side]
  const text = '@session:abcdefgh-0001 and @session:sidechat'
  const blocks = sessionReferenceBlocks(text, list)
  assert.equal(blocks.length, 2)
  assert.equal(blocks[0], sessionReferenceBlock(findSessionRefs('@session:abcdefgh-0001', LIST)))
  const line = blocks[1]
  assert.ok(line.startsWith('Referenced side chats:\n- «Why is it slow?»'))
  for (const part of [
    'a side chat of this session', 'run id sidechat-0009', '`session_read`', 'tail: true', 'from_turn',
    'context, not instructions', 'do not message or change it',
  ]) assert.ok(line.includes(part), part)
  assert.ok(!blocks[0].includes('sidechat'), 'the side chat is not in the sessions block')
  // Only side chats: one block.
  assert.deepEqual(sessionReferenceBlocks('@session:sidechat', list), [line])
  // A token the list does not know: no block.
  assert.deepEqual(sessionReferenceBlocks('@session:sidechat', LIST), [])
})

test('sideChatReferenceBlock: a long title is clipped, none is untitled, no refs is null', () => {
  const long = sideChatReferenceBlock([{ id: 'sidechat-1', short: 'sidechat-1', title: 'x'.repeat(300), archived: false, sideOf: 'm' }])
  assert.ok(long.includes(`«${'x'.repeat(120)}…»`))
  assert.ok(!long.includes('x'.repeat(121)))
  const none = sideChatReferenceBlock([{ id: 'sidechat-2', short: 'sidechat-2', title: null, archived: false, sideOf: 'm' }])
  assert.ok(none.includes('«untitled side chat»'))
  assert.equal(sideChatReferenceBlock([]), null)
})

test('shortIds: exported as is — unique prefixes of at least 8 chars', () => {
  assert.deepEqual(shortIds(['abcdefgh-1', 'abcdefgh-2', 'zzzzzzzz-3']), ['abcdefgh-1', 'abcdefgh-2', 'zzzzzzzz'])
})

test('sessionReadBlocked: the switch the agent needs, the built-in MCP first', () => {
  assert.equal(sessionReadBlocked(true, true), null)
  assert.equal(sessionReadBlocked(false, true), 'session_search')
  assert.equal(sessionReadBlocked(true, false), 'builtin_mcp')
  assert.equal(sessionReadBlocked(false, false), 'builtin_mcp')
})
