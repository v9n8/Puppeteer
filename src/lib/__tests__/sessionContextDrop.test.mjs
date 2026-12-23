// Unit tests for lib/sessionContextDrop.ts (History sessions dropped on the composer).
// Run: node --test src/lib/__tests__/sessionContextDrop.test.mjs
import { describe, test } from 'node:test'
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
const {
  DIGEST_TITLE_MAX, DROP_REASON_ORDER, SESSION_DRAG_THRESHOLD_PX, claimDigestIds, clipDigestTitle, digestRefusal,
  dragClickGuard, dragIds, dropReasons, filterDroppedSessions, insertSessionTokens, pastDragThreshold,
  readDigestRecords, readSessionDigest, sessionDigestExcerpt,
} = await import('../sessionContextDrop.ts')
const { projectSessions, sessionReferenceBlocks, sessionToken } = await import('../sessionMentions.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')

const run = (id, extra = {}) => ({
  id, project_id: 'p1', title: `Title ${id}`, pinned: false, conductor_run_id: null, archived_at: null,
  created_at: '2026-12-01T00:00:00Z', started_at: null, finished_at: null, last_activity_at: null, ...extra,
})
const runs = [
  run('aaaaaaaa-1111', { last_activity_at: '2026-12-05T00:00:00Z' }),
  run('bbbbbbbb-2222', { project_id: 'p2' }),
  run('cccccccc-3333'),
  run('dddddddd-4444', { conductor_run_id: 'aaaaaaaa-1111' }),
  run('eeeeeeee-5555', { last_activity_at: '2026-12-04T00:00:00Z' }),
  run('ffffffff-6666', { last_activity_at: '2026-12-03T00:00:00Z' }),
]
const runMap = new Map(runs.map((r) => [r.id, r]))
const SELF = 'cccccccc-3333'
const list = projectSessions(runs, 'p1', SELF)
const ctx = (over = {}) => ({ runs: runMap, list, projectId: 'p1', selfId: SELF, sideChatIds: new Set(), draft: '', ...over })
const byId = (id) => list.find((s) => s.id === id)

test('a press turns into a drag at 5 px, not before', () => {
  assert.equal(SESSION_DRAG_THRESHOLD_PX, 5)
  assert.equal(pastDragThreshold(4.9, 0), false)
  assert.equal(pastDragThreshold(3, 3), false)
  assert.equal(pastDragThreshold(5, 0), true)
  assert.equal(pastDragThreshold(-3, -4), true)
})

test('dragIds: a selected row drags the selection in list order; an unselected row drags alone', () => {
  assert.deepEqual(dragIds('b', ['a', 'b', 'c']), ['a', 'b', 'c'])
  assert.deepEqual(dragIds('x', ['a', 'b', 'c']), ['x'])
  assert.deepEqual(dragIds('x', []), ['x'])
})

test('filterDroppedSessions: one reason per refused session; only same-project list sessions pass, in drag order', () => {
  const drop = ['ffffffff-6666', 'bbbbbbbb-2222', SELF, 'dddddddd-4444', 'eeeeeeee-5555', 'aaaaaaaa-1111', 'ffffffff-6666', 'gone-9999']
  const out = filterDroppedSessions(drop, ctx({ sideChatIds: new Set(['eeeeeeee-5555']), draft: `see @session:${byId('aaaaaaaa-1111').short} ` }))
  assert.deepEqual(out.accepted.map((s) => s.id), ['ffffffff-6666'])
  assert.deepEqual(out.rejected, [
    { id: 'bbbbbbbb-2222', reason: 'other_project' },
    { id: SELF, reason: 'self' },
    { id: 'dddddddd-4444', reason: 'worker' },
    { id: 'eeeeeeee-5555', reason: 'side_chat' },
    { id: 'aaaaaaaa-1111', reason: 'referenced' },
    { id: 'ffffffff-6666', reason: 'referenced' },
    { id: 'gone-9999', reason: 'unavailable' },
  ])
  for (const s of out.accepted) assert.ok(list.includes(s))
})

test('filterDroppedSessions: drag order kept; a run missing from the list is refused (fail closed)', () => {
  const out = filterDroppedSessions(['ffffffff-6666', 'aaaaaaaa-1111', 'eeeeeeee-5555'], ctx())
  assert.deepEqual(out.accepted.map((s) => s.id), ['ffffffff-6666', 'aaaaaaaa-1111', 'eeeeeeee-5555'])
  assert.deepEqual(out.rejected, [])
  const narrow = filterDroppedSessions(['aaaaaaaa-1111'], ctx({ list: list.filter((s) => s.id !== 'aaaaaaaa-1111') }))
  assert.deepEqual(narrow, { accepted: [], rejected: [{ id: 'aaaaaaaa-1111', reason: 'unavailable' }] })
})

test('dropReasons: each reason once, in a fixed order', () => {
  assert.deepEqual(dropReasons([{ reason: 'side_chat' }, { reason: 'self' }, { reason: 'side_chat' }, { reason: 'referenced' }]),
    ['referenced', 'self', 'side_chat'])
  assert.deepEqual(dropReasons([]), [])
  assert.equal(DROP_REASON_ORDER.length, 6)
})

test('insertSessionTokens: at the caret, spaced like a popup pick', () => {
  assert.deepEqual(insertSessionTokens('', 0, ['@session:aaaaaaaa']), { text: '@session:aaaaaaaa ', caret: 18 })
  assert.deepEqual(insertSessionTokens('see this', 3, ['@session:aaaaaaaa']), { text: 'see @session:aaaaaaaa this', caret: 21 })
  assert.deepEqual(insertSessionTokens('seethis', 3, ['@x']), { text: 'see @x this', caret: 7 })
  assert.deepEqual(insertSessionTokens('see ', 4, ['@x']), { text: 'see @x ', caret: 7 })
  assert.deepEqual(insertSessionTokens('ab', 99, ['@x']), { text: 'ab @x ', caret: 6 })
  assert.deepEqual(insertSessionTokens('ab', -4, ['@x']), { text: '@x ab', caret: 3 })
  assert.deepEqual(insertSessionTokens('ab', 1, []), { text: 'ab', caret: 1 })
})

test('insertSessionTokens: two sessions go in drag order', () => {
  assert.deepEqual(insertSessionTokens('x', 1, ['@session:ffffffff', '@session:aaaaaaaa']).text, 'x @session:ffffffff @session:aaaaaaaa ')
})

test('a dropped token makes the same reference block as a typed one, and no transcript', () => {
  const s = byId('eeeeeeee-5555')
  const dropped = insertSessionTokens('look at', 7, [sessionToken(s)]).text
  const typed = `look at @session:${s.short} `
  assert.equal(dropped, typed)
  const blocks = sessionReferenceBlocks(dropped, list)
  assert.deepEqual(blocks, sessionReferenceBlocks(typed, list))
  assert.equal(blocks.length, 1)
  assert.match(blocks[0], /run id eeeeeeee-5555/)
  assert.doesNotMatch(blocks[0], /Question|Answer/)
})

test('digestRefusal: only a session this composer still offers, and a side chat gets its own reason', () => {
  assert.equal(digestRefusal('aaaaaaaa-1111', list, new Set()), null)
  assert.equal(digestRefusal('bbbbbbbb-2222', list, new Set()), 'unavailable')
  assert.equal(digestRefusal('gone-9999', list, new Set()), 'unavailable')
  assert.equal(digestRefusal('aaaaaaaa-1111', list, new Set(['aaaaaaaa-1111'])), 'side_chat')
})

test('claimDigestIds: an id already being read is skipped, so a second click adds no second card', () => {
  const reading = new Set()
  assert.deepEqual(claimDigestIds(['a', 'b', 'a'], reading), ['a', 'b'])
  assert.deepEqual(claimDigestIds(['b', 'c'], reading), ['c'])
  reading.delete('a')
  assert.deepEqual(claimDigestIds(['a'], reading), ['a'])
})

test('dragClickGuard: swallows only the click after a real drag', () => {
  const target = new EventTarget()
  const guard = dragClickGuard(target)
  guard.press(() => true)
  target.dispatchEvent(new Event('pointerup'))
  assert.equal(guard.take(), true)
  assert.equal(guard.take(), false)
  guard.press(() => false)
  target.dispatchEvent(new Event('pointerup'))
  assert.equal(guard.take(), false)
})

test('dragClickGuard: a drag ended without pointerup (cancel, blur) does not eat the next modifier click', () => {
  const target = new EventTarget()
  const guard = dragClickGuard(target)
  guard.press(() => true)
  // No pointerup: the drag ended by pointercancel or blur. Next press is a ⌘-click (no drag).
  guard.press()
  target.dispatchEvent(new Event('pointerup'))
  assert.equal(guard.take(), false)
})

const labels = { question: 'Q', answer: 'A' }
const text = { head: 'Summary of «S»', cutNote: '… (shortened, see «S»)', labels }
const claude = [
  { type: 'user', message: { role: 'user', content: 'What does f do?' } },
  { type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id: 't1', name: 'Read', input: {} }] }, parent_tool_use_id: null },
  { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't1', content: 'secret tool output', is_error: false }] } },
  { type: 'assistant', message: { id: 'm1', role: 'assistant', content: [{ type: 'text', text: 'It maps.' }] }, parent_tool_use_id: null },
  { type: 'result', subtype: 'success', is_error: false, result: 'It maps.' },
].map((r) => JSON.stringify(r))
const codex = [
  { type: 'user', message: { role: 'user', content: 'Why?' } },
  { type: 'assistant', message: { id: 'c0', role: 'assistant', content: [{ type: 'text', text: 'Thinking aloud.' }], phase: 'commentary' } },
  { type: 'assistant', message: { id: 'c1', role: 'assistant', content: [{ type: 'text', text: 'Speed.' }], phase: 'final_answer' } },
  { type: 'result' },
].map((r) => JSON.stringify(r))

test('sessionDigestExcerpt: the head names the session, then the turns (Claude and Codex)', () => {
  assert.equal(sessionDigestExcerpt(parseStreamLogWindow(claude).entries, text), 'Summary of «S»\n\n**Q:** What does f do?\n\n**A:** It maps.')
  assert.equal(sessionDigestExcerpt(parseStreamLogWindow(codex).entries, text), 'Summary of «S»\n\n**Q:** Why?\n\n**A:** Speed.')
  // Nothing finished yet.
  assert.equal(sessionDigestExcerpt(parseStreamLogWindow(claude.slice(0, 2)).entries, text), null)
})

test('sessionDigestExcerpt: over the limit it is cut, fits, and ends with the note naming the session', () => {
  const entries = parseStreamLogWindow(claude).entries
  const out = sessionDigestExcerpt(entries, text, 60)
  assert.ok(out.length <= 60, out)
  assert.ok(out.startsWith('Summary of «S»\n\n**Q:**'))
  assert.ok(out.endsWith('\n\n… (shortened, see «S»)'))
})

test('readDigestRecords: pages forward until the end, a stuck cursor, enough, or the page cap; complete only at the end', async () => {
  const pages = { 0: { records: ['a'], cursor: 10, has_more: true }, 10: { records: ['b'], cursor: 20, has_more: false } }
  const calls = []
  const reader = (p) => async (after) => {
    calls.push(after)
    return p(after)
  }
  assert.deepEqual(await readDigestRecords(reader((a) => pages[a]), () => false), { records: ['a', 'b'], complete: true })
  assert.deepEqual(calls, [0, 10])
  assert.deepEqual(
    await readDigestRecords(reader(() => ({ records: ['s'], cursor: 0, has_more: true })), () => false),
    { records: ['s'], complete: false },
  )
  assert.deepEqual(await readDigestRecords(reader((a) => pages[a]), () => true), { records: ['a'], complete: false })
  let n = 0
  const endless = reader(() => ({ records: [`r${n}`], cursor: ++n * 10, has_more: true }))
  const capped = await readDigestRecords(endless, () => false, 3)
  assert.equal(capped.records.length, 3)
  assert.equal(capped.complete, false)
})

test('readDigestRecords: enough sees each new page once, not everything read so far', async () => {
  const pages = { 0: { records: ['a'], cursor: 10, has_more: true }, 10: { records: ['b'], cursor: 20, has_more: true }, 20: { records: ['c'], cursor: 30, has_more: false } }
  const seen = []
  await readDigestRecords(async (a) => pages[a], (page) => { seen.push([...page]); return false })
  assert.deepEqual(seen, [['a'], ['b']])
})

describe('readSessionDigest', () => {
  const twoPages = { 0: { records: claude, cursor: 10, has_more: true }, 10: { records: codex, cursor: 20, has_more: false } }
  const reader = (calls) => async (after) => {
    calls.push(after)
    return twoPages[after]
  }
  const note = `\n\n${text.cutNote}`
  const full = sessionDigestExcerpt(parseStreamLogWindow([...claude, ...codex]).entries, text)
  const firstOnly = sessionDigestExcerpt(parseStreamLogWindow(claude).entries, text)

  test('the whole log read and fitting: every turn, no note', async () => {
    const calls = []
    assert.equal(await readSessionDigest(reader(calls), text), full)
    assert.ok(!full.endsWith(note))
    assert.deepEqual(calls, [0, 10])
  })

  test('stopped at the page cap with more to read: the card says it was shortened', async () => {
    const out = await readSessionDigest(reader([]), text, 20_000, 1)
    assert.equal(out, firstOnly + note)
  })

  test('early stop measures with the card labels and room, then adds the note', async () => {
    const page1 = firstOnly.length - `${text.head}\n\n`.length
    const calls = []
    // Room for the first page's turns only: it stops there and says so.
    const out = await readSessionDigest(reader(calls), text, `${text.head}\n\n`.length + note.length + page1 - 1, 5)
    assert.deepEqual(calls, [0])
    assert.ok(out.endsWith(note), out)
    // Room for exactly the first page: it reads on.
    const calls2 = []
    await readSessionDigest(reader(calls2), text, `${text.head}\n\n`.length + note.length + page1, 5)
    assert.deepEqual(calls2, [0, 10])
  })
})

test('clipDigestTitle: a very long title is clipped so the card still has room for turns', () => {
  const long = 'T'.repeat(30_000)
  const clipped = clipDigestTitle(long)
  assert.ok(clipped.length <= DIGEST_TITLE_MAX)
  assert.ok(clipped.endsWith('…'))
  assert.equal(clipDigestTitle('Short'), 'Short')
  // Never ends on half of a surrogate pair.
  const emoji = 'a'.repeat(DIGEST_TITLE_MAX - 2) + '😀😀'
  assert.ok(!/[\ud800-\udbff]…$/.test(clipDigestTitle(emoji)))
  const entries = parseStreamLogWindow(claude).entries
  const cardText = (title) => ({ head: `Summary of «${title}»`, cutNote: `… (shortened, see «${title}»)`, labels })
  assert.equal(sessionDigestExcerpt(entries, cardText(long)), null)
  assert.match(sessionDigestExcerpt(entries, cardText(clipped)), /\*\*A:\*\* It maps\./)
})
