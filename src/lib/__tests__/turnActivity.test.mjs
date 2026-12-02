// Unit tests for lib/turnActivity.ts (folding a turn's tool calls, thinking,
// file edits and the narration between them into one block). Run: node --test src/lib/__tests__/turnActivity.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { activityMatches, activityOpen, foldsAway, formatActivityDuration, isSignificantText, turnActivity } from '../turnActivity.ts'

const user = (text) => ({ kind: 'user', text })
const text = (t, extra = {}) => ({ kind: 'text', text: t, ...extra })
const thinking = (t) => ({ kind: 'thinking', text: t })
const tool = (name, input = {}, result) => ({ kind: 'tool', id: name, name, input, ...(result ? { result } : {}) })
const ok = (content = 'ok') => ({ content, is_error: false })
const fail = (content = 'boom') => ({ content, is_error: true })
const result = (extra = {}) => ({ kind: 'result', text: '', is_error: false, ...extra })

// [header at, keyAt, members, steps, filesEdited, errors, durationMs, running] per block.
const blocks = (entries, running = false) =>
  turnActivity(entries, running).blocks.map((b) => [
    b.at, b.keyAt, b.members, b.steps, b.filesEdited, b.errors, b.durationMs, b.running,
  ])

test('turnActivity: tools, thinking, diff cards and the narration before the last step fold; the answer stays out', () => {
  const entries = [
    user('fix it'),
    thinking('hm'),
    text('Looking at the file.'),
    tool('Read', { file_path: '/a.ts' }, ok()),
    tool('Edit', { file_path: '/a.ts', old_string: 'a', new_string: 'b' }, ok()),
    text('Fixed: renamed a to b.'),
    result({ duration_ms: 12300 }),
  ]
  assert.deepEqual(blocks(entries), [[1, 0, [1, 2, 3, 4], 3, 1, 0, 12300, false]], 'the narration is no step')
  const map = turnActivity(entries, false)
  assert.equal(map.headerAt.get(1), 0)
  assert.equal(map.memberOf.get(2), 0, 'text between steps is folded')
  assert.deepEqual(map.blocks[0].narration, [2])
  assert.equal(map.memberOf.get(4), 0, 'the diff card of a good edit folds')
  assert.equal(map.memberOf.has(5), false, 'the answer is not folded')
  assert.equal(map.memberOf.has(6), false, 'the result is not folded')
})

test('turnActivity: the main agent\'s text before the last step folds, after it does not; members keep their order', () => {
  const entries = [user('q'), text('first'), tool('Bash', { command: 'ls' }, ok()), text('second'), tool('Grep', {}, ok()), text('answer 1'), text('answer 2')]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 2, 3, 4])
  assert.deepEqual(map.blocks[0].narration, [1, 3])
  assert.equal(map.blocks[0].steps, 2, 'narration adds no step')
  assert.equal(map.blocks[0].at, 1, 'the header sits at the first member, above the narration before the first tool')
  for (const i of [5, 6]) assert.equal(map.memberOf.has(i), false, `answer ${i}`)
})

test('turnActivity: a turn of prose only gets no block', () => {
  assert.deepEqual(blocks([user('hi'), text('hello'), result()]), [])
})

test('turnActivity: a settled turn without an answer keeps its last narration out; earlier ones fold', () => {
  const entries = [user('q'), text('let me run it'), tool('Bash', { command: 'make' })]
  assert.deepEqual(blocks(entries), [[2, 0, [2], 1, 0, 0, null, false]])

  const stopped = [
    user('q'), text('Reading.'), tool('Read', {}, ok()), text('Now the build.'), tool('Bash', { command: 'make' }),
    text('', { streaming: false }), { kind: 'injected', source: 'interrupt', text: 'stopped' },
  ]
  const map = turnActivity(stopped, false)
  assert.deepEqual(map.blocks[0].members, [1, 2, 4], 'an empty text after the last step is no answer')
  assert.deepEqual(map.blocks[0].narration, [1])
  assert.equal(map.memberOf.has(3), false, 'the last narration stays out')
})

test('turnActivity: each turn has its own block, keyed by its prompt', () => {
  const entries = [user('a'), tool('Read', {}, ok()), text('A'), user('b'), tool('Glob', {}, ok()), text('B')]
  assert.deepEqual(blocks(entries), [
    [1, 0, [1], 1, 0, 0, null, false],
    [4, 3, [4], 1, 0, 0, null, false],
  ])
})

test('turnActivity: entries before the first prompt (window head) form a block keyed by its first member', () => {
  const entries = [text('tail commentary'), tool('Read', {}, ok()), text('tail answer'), user('next')]
  assert.deepEqual(blocks(entries), [[0, 0, [0, 1], 1, 0, 0, null, false]])
})

test('turnActivity: streaming — the last turn runs; its short text after the last step folds too', () => {
  const live = [user('q'), tool('Read', {}, ok()), text('now I will', { streaming: true })]
  assert.deepEqual(blocks(live, true), [[1, 0, [1, 2], 1, 0, 0, null, true]])
  assert.equal(turnActivity(live, true).memberOf.get(2), 0, 'it may be the narration of the next tool')
  assert.equal(turnActivity(live, false).memberOf.has(2), false, 'once settled it is the answer')

  const next = [...live.slice(0, 2), text('now I will'), tool('Bash', { command: 'ls' })]
  assert.deepEqual(blocks(next, true), [[1, 0, [1, 2, 3], 2, 0, 0, null, true]], 'the new step streams into the block; the count grows')

  // Only the last turn is the running one.
  const two = [user('a'), tool('Read', {}, ok()), text('A'), user('b'), tool('Bash', {})]
  assert.deepEqual(turnActivity(two, true).blocks.map((b) => b.running), [false, true])
})

test('turnActivity: a running turn has no duration even when an old result is around', () => {
  // The result closed the first engine turn; the one after it is the running one.
  const entries = [user('q'), tool('Read', {}, ok()), text('a'), result({ duration_ms: 5000 }), tool('Bash', {})]
  assert.deepEqual(turnActivity(entries, true).blocks.map((b) => [b.durationMs, b.running]), [[5000, false], [null, true]])
  assert.deepEqual(turnActivity(entries, false).blocks.map((b) => [b.durationMs, b.running]), [[5000, false], [null, false]])
})

test('turnActivity: errors stay visible; failed tool calls are counted, not shown', () => {
  const entries = [
    user('q'),
    tool('Bash', { command: 'false' }, fail()),
    { kind: 'error', text: 'stderr line' },
    tool('Bash', { command: 'true' }, ok()),
    text('done'),
    result({ is_error: true, text: 'Failed' }),
  ]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 3])
  assert.equal(map.blocks[0].errors, 1)
  assert.equal(map.memberOf.has(2), false, 'a stderr line is never folded')
  assert.equal(map.memberOf.has(5), false, 'a failed result is never folded')
})

test('turnActivity: a question, a plan, a compaction, a slash command and a conductor nudge stay visible', () => {
  const entries = [
    user('q'),
    tool('Read', {}, ok()),
    tool('AskUserQuestion', { questions: [] }, ok('yes')),
    { kind: 'compact', summary: 's' },
    { kind: 'command', name: '/compact' },
    { kind: 'injected', source: 'session', text: 'nudge' },
    { kind: 'injected', source: 'skill', label: 'pdf', text: 'body' },
    { kind: 'log', level: 'info', text: 'note' },
    tool('ExitPlanMode', { plan: '# plan' }),
    text('answer'),
  ]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 6, 7])
  assert.equal(map.blocks[0].steps, 1, 'shown tools are not counted as folded steps')
})

test('turnActivity: a turn whose only steps must stay visible gets no block', () => {
  const entries = [user('q'), text('I need to ask'), tool('AskUserQuestion', {}), text('thanks')]
  assert.deepEqual(blocks(entries), [])
})

test('turnActivity: compact / command / injected do not split a turn', () => {
  const entries = [user('q'), tool('Read', {}, ok()), { kind: 'compact', summary: 's' }, { kind: 'command', name: '/x' }, tool('Grep', {}, ok()), text('a')]
  assert.deepEqual(blocks(entries), [[1, 0, [1, 4], 2, 0, 0, null, false]])
})

test('turnActivity: a steer (a new user message) starts the next turn', () => {
  const entries = [user('q'), tool('Read', {}, ok()), user('steer: also do X'), tool('Edit', { file_path: '/x' }, ok()), text('done')]
  assert.deepEqual(blocks(entries, true), [[1, 0, [1], 1, 0, 0, null, false], [3, 2, [3, 4], 1, 1, 0, null, true]])
})

test('turnActivity: a turn that only edits files folds its edits', () => {
  const entries = [user('q'), tool('Edit', { file_path: '/a.ts' }, ok()), tool('MultiEdit', { file_path: '/b.ts' }, ok()), tool('Write', { file_path: '/c.ts' }, ok()), text('done')]
  assert.deepEqual(blocks(entries), [[1, 0, [1, 2, 3], 3, 3, 0, null, false]])
})

test('turnActivity: good and failed edits both fold and count as steps; only good ones count as files edited', () => {
  const entries = [
    user('q'),
    tool('Read', {}, ok()),
    tool('Edit', { file_path: '/a.ts' }, ok()),
    tool('Edit', { file_path: '/b.ts' }, ok()),
    tool('Edit', { file_path: '/c.ts' }, fail()),
    text('done'),
  ]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 2, 3, 4])
  assert.equal(map.blocks[0].steps, 4)
  assert.equal(map.blocks[0].filesEdited, 2)
  assert.equal(map.blocks[0].errors, 1)
})

test('turnActivity: files edited are distinct, successful edit / write targets (Codex multi-file too)', () => {
  const entries = [
    user('q'),
    tool('Edit', { file_path: '/a.ts' }, ok()),
    tool('Edit', { file_path: '/a.ts' }, ok()),
    tool('Write', { file_path: '/b.ts', content: 'x' }, ok()),
    tool('Edit', { file_path: '/c.ts' }, fail()),
    tool('Read', { file_path: '/d.ts' }, ok()),
    tool('Edit', { changes: [{ path: '/e.ts', kind: 'update', diff: '' }, { path: '/f.ts', kind: 'add', diff: '' }] }, ok()),
    text('done'),
  ]
  assert.equal(turnActivity(entries, false).blocks[0].filesEdited, 4)
})

test('foldsAway: kinds that fold vs. stay', () => {
  assert.equal(foldsAway({ kind: 'tool', name: 'Bash' }), true)
  assert.equal(foldsAway({ kind: 'tool', name: 'mcp__srv__do' }), true)
  assert.equal(foldsAway({ kind: 'tool', name: 'AskUserQuestion' }), false)
  assert.equal(foldsAway({ kind: 'tool', name: 'ExitPlanMode' }), false)
  for (const name of ['Edit', 'MultiEdit', 'Write', 'NotebookEdit']) {
    assert.equal(foldsAway({ kind: 'tool', name, result: { content: 'ok', is_error: false } }), true, name)
  }
  assert.equal(foldsAway({ kind: 'thinking' }), true)
  for (const kind of ['user', 'text', 'result', 'error', 'compact', 'command', 'system', 'ide-context']) {
    assert.equal(foldsAway({ kind }), false, kind)
  }
  assert.equal(foldsAway({ kind: 'injected', source: 'session' }), false)
  assert.equal(foldsAway({ kind: 'injected', source: 'system' }), true)
  assert.equal(foldsAway({ kind: 'injected', source: 'interrupt' }), false)
})

test('turnActivity: a subagent\'s text still folds, as no narration; the main agent\'s answer after its card does not', () => {
  const entries = [user('q'), text('delegating'), tool('Agent', { description: 'look' }), text('sub says', { sub: true, parent: 'nope' }), text('answer')]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 2, 3])
  assert.deepEqual(map.blocks[0].narration, [1])
  assert.equal(map.memberOf.has(4), false)
})

test('activityOpen: closed by default, running or not; a reader choice wins, then a find hit', () => {
  assert.equal(activityOpen({}), false)
  assert.equal(activityOpen({ findHit: true }), true)
  assert.equal(activityOpen({ choice: false, findHit: true }), false)
  assert.equal(activityOpen({ choice: true }), true)
})

test('activityOpen: a running turn\'s block is closed; a find hit inside it still opens it', () => {
  const live = [user('q'), thinking('hm'), tool('Bash', { command: 'make needle' })]
  const map = turnActivity(live, true)
  assert.equal(map.blocks[0].running, true)
  assert.equal(activityOpen({}), false)
  assert.equal(activityOpen({ findHit: activityMatches(live, map.blocks[0], 'needle') }), true)
})

test('activityMatches: thinking and tool header fields; case handling', () => {
  const entries = [
    user('needle in prompt'),
    text('Checking the needle'),
    tool('Bash', { command: 'grep -r foo', description: 'Search for foo' }, ok('hidden output needle')),
    thinking('pondering the Parser'),
    tool('Edit', { file_path: '/src/lib/zebra.ts' }, ok()),
    text('answer mentions needle'),
  ]
  const block = turnActivity(entries, false).blocks[0]
  assert.equal(activityMatches(entries, block, 'parser'), true)
  assert.equal(activityMatches(entries, block, 'parser', true), false)
  assert.equal(activityMatches(entries, block, 'Search for'), true)
  assert.equal(activityMatches(entries, block, 'zebra'), true, 'an edit\'s file path is inside the block')
  assert.equal(activityMatches(entries, block, 'bash'), true)
  assert.equal(activityMatches(entries, block, 'checking the'), true, 'the narration is inside the block')
  // Not in the block: the prompt and the answer are outside; collapsed tool output is not shown.
  assert.equal(activityMatches(entries, block, 'in prompt'), false)
  assert.equal(activityMatches(entries, block, 'answer mentions'), false)
  assert.equal(activityMatches(entries, block, 'hidden output'), false)
  assert.equal(activityMatches(entries, block, ''), false)
})

test('activityMatches: the text of a folded edit, multi-edit or write diff card opens its block', () => {
  const entries = [
    user('fix it'),
    text('Looking'),
    tool('Edit', { file_path: '/a.ts', old_string: 'oldNeedle', new_string: 'uniqueNeedle()' }, ok()),
    tool('MultiEdit', { file_path: '/b.ts', edits: [{ old_string: 'x', new_string: 'multiNeedle' }] }, ok()),
    tool('Write', { file_path: '/c.ts', content: 'export const writeNeedle = 1' }, ok()),
    text('Done'),
    result(),
  ]
  const block = turnActivity(entries, false).blocks[0]
  assert.equal(activityMatches(entries, block, 'uniqueNeedle'), true, 'new text of an edit')
  assert.equal(activityMatches(entries, block, 'oldneedle'), true, 'removed text of an edit')
  assert.equal(activityMatches(entries, block, 'multiNeedle'), true, 'one edit of a multi-edit')
  assert.equal(activityMatches(entries, block, 'writeNeedle'), true, 'content of a write')
})

const LONG = 'x'.repeat(200)

test('isSignificantText: the branches of a deliverable vs. a narration', () => {
  assert.equal(isSignificantText(''), false, 'empty')
  assert.equal(isSignificantText('   \n\t '), false, 'blank after trim')
  assert.equal(isSignificantText(LONG), true, '200 chars, no structure')
  assert.equal(isSignificantText('x'.repeat(199)), false, '199 chars on one line, no structure')
  assert.equal(isSignificantText(`  ${'x'.repeat(198)}  `), false, 'length counts after trim')
  const list39 = '- one\n- two\n- three and some more words'
  assert.equal(list39.length, 39)
  assert.equal(isSignificantText(list39), false, 'under 40 chars, even with a list')
  assert.equal(isSignificantText('- first item of the list here\n- second it'), true, 'a list, 40+ chars')
  assert.equal(isSignificantText('Plan for the change follows below now: 1. a'), false, 'a number mid-line is no list')
  assert.equal(isSignificantText('## Summary of what changed in the codebase'), true, 'a heading, 40 chars')
  assert.equal(isSignificantText('1) first thing to do in the whole change ok'), true, 'a numbered list')
  assert.equal(isSignificantText('First paragraph is here.\n\nSecond one is here.'), true, 'two paragraphs')
  assert.equal(isSignificantText('A first line with some words\nand a second line'), true, 'two lines with content')
  assert.equal(isSignificantText('One long sentence with no structure at all.'), false, 'one line, 40+ chars')
})

test('turnActivity: significant text before the last step stays out', () => {
  const summary = '## Findings\n- the parser drops CRLF\n- the test is missing'
  const entries = [
    user('q'), text('Reading.'), tool('Read', {}, ok()), text(summary), text(LONG), tool('Bash', {}, ok()),
    text('- ok\n- go'), tool('Grep', {}, ok()), text('Done.'),
  ]
  const map = turnActivity(entries, false)
  assert.deepEqual(map.blocks[0].members, [1, 2, 5, 6, 7])
  assert.deepEqual(map.blocks[0].narration, [1, 6], 'a 10-char list is a narration')
  assert.equal(map.blocks[0].steps, 3)
})

test('turnActivity: a final_answer text never folds, even before a step or while running', () => {
  const entries = [
    user('q'), text('Checking.', { phase: 'commentary' }), tool('Bash', {}, ok()),
    text('It is fixed.', { phase: 'final_answer' }), tool('Bash', {}, ok()), text('Short.', { phase: 'final_answer' }),
  ]
  for (const running of [false, true]) {
    const map = turnActivity(entries, running)
    assert.deepEqual(map.blocks[0].members, [1, 2, 4], `running=${running}`)
    assert.deepEqual(map.blocks[0].narration, [1], `running=${running}`)
  }
})

test('turnActivity: a running turn folds a short last text, shows a significant one, and previews the latest narration', () => {
  const short = [user('q'), text('Reading the file.'), tool('Read', {}, ok()), text('  \n  Now   the\ttests.\nSecond line', { streaming: true })]
  const live = turnActivity(short, true).blocks[0]
  assert.deepEqual(live.narration, [1, 3])
  assert.equal(live.preview, 'Now the tests.', 'first line with content, whitespace collapsed')

  const answer = [...short.slice(0, 3), text(LONG, { streaming: true })]
  const b = turnActivity(answer, true).blocks[0]
  assert.equal(b.members.includes(3), false, 'a long answer streams out of the block')
  assert.equal(b.preview, 'Reading the file.', 'the latest folded narration')

  const empty = [...short.slice(0, 3), text('', { streaming: true })]
  assert.equal(turnActivity(empty, true).blocks[0].preview, 'Reading the file.', 'a narration with no text yet is skipped')

  const noText = [user('q'), tool('Read', {}, ok())]
  assert.equal(turnActivity(noText, true).blocks[0].preview, null, 'no narration yet')
  assert.equal(turnActivity(short, false).blocks[0].preview, null, 'a settled turn has no preview')
})

test('turnActivity: narration does not make a block of a turn with no step', () => {
  assert.deepEqual(blocks([user('q'), text('I need to ask'), tool('AskUserQuestion', {}), text('thanks')], true), [])
})

test('formatActivityDuration', () => {
  assert.equal(formatActivityDuration(850), '850ms')
  assert.equal(formatActivityDuration(12_340), '12.3s')
  assert.equal(formatActivityDuration(245_000), '4m 05s')
  assert.equal(formatActivityDuration(3_720_000), '1h 02m')
})
