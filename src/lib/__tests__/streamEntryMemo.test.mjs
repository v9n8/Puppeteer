// Unit tests for lib/streamEntryMemo.ts: the per-entry v-memo deps of
// components/StreamLog.vue. A memo hit is judged with Vue's own `isMemoSame`,
// so "hit" here is what the compiled `v-for` + `v-memo` does at render time.
// Fixtures go through lib/streamEvents for both engines (Claude SDK messages,
// Codex items as the Codex sidecar emits them).
// Run: node --test src/lib/__tests__/streamEntryMemo.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'
import { isMemoSame } from 'vue'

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
const { entryFolded, entryMemo, entryStepClass, extendsSeen, openToolCards, scanStart } = await import('../streamEntryMemo.ts')
const { applyStreamEvent, createStreamState, parseStreamLog } = await import('../streamEvents.ts')
const { subagentFindHits, turnActivity } = await import('../turnActivity.ts')
const { subagentGroups } = await import('../subagentGroups.ts')
const { thinkingFindHits } = await import('../thinkingFold.ts')
const { turnFooters } = await import('../turnActions.ts')
const { failureRows } = await import('../turnFailureRows.ts')

const se = (event, parent = null) => ({ type: 'stream_event', event, parent_tool_use_id: parent })
const assistant = (content, parent = null) => ({ type: 'assistant', message: { role: 'assistant', content }, parent_tool_use_id: parent })
const userMsg = (content, parent = null) => ({ type: 'user', message: { role: 'user', content }, parent_tool_use_id: parent })
const use = (id, name, input, parent = null) => assistant([{ type: 'tool_use', id, name, input }], parent)
const res = (id, content, parent = null) => userMsg([{ type: 'tool_result', tool_use_id: id, content, is_error: false }], parent)
const textStart = (index) => se({ type: 'content_block_start', index, content_block: { type: 'text', text: '' } })
const textDelta = (index, text) => se({ type: 'content_block_delta', index, delta: { type: 'text_delta', text } })

// Claude: a turn (thinking, Bash, Edit, a background Agent, a task card, the
// answer), then a second prompt while the sub-agent still works (late mark) and
// the answer streaming in.
//   0 system · 1 user · 2 thinking · 3 Bash · 4 Edit · 5 Agent · 6 TaskCreate
//   7 text · 8 result · 9 user · 10 Read (sub-agent, late mark) · 11 text (streaming)
function claudeRun() {
  const state = createStreamState()
  for (const e of [
    { type: 'system', subtype: 'init', session_id: 's', model: 'claude-x', cwd: '/w', tools: [] },
    userMsg('find the bug'),
    se({ type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '' } }),
    se({ type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: 'Look' } }),
    assistant([{ type: 'thinking', thinking: 'Look around' }]),
    use('b1', 'Bash', { command: 'ls', description: 'list' }), res('b1', 'a.ts\n'),
    use('e1', 'Edit', { file_path: '/w/a.ts', old_string: 'a', new_string: 'b' }), res('e1', 'ok'),
    use('a1', 'Agent', { description: 'look', prompt: 'look at a.ts', run_in_background: true }), res('a1', 'started'),
    use('t1', 'TaskCreate', { subject: 'x' }), res('t1', 'Task #1 created'),
    assistant([{ type: 'text', text: 'Fixed it.' }]),
    { type: 'result', subtype: 'success', result: 'Fixed it.', is_error: false, duration_ms: 1200 },
    userMsg('next'),
    use('r1', 'Read', { file_path: '/w/a.ts' }, 'a1'), res('r1', 'body', 'a1'),
    textStart(0), textDelta(0, 'Wor'),
  ]) applyStreamEvent(state, e)
  return state
}

// Codex: a saved log (prompt, a `[log:info]` diagnostic line, a shell command,
// one patch over two files), then live: a running command and streaming text.
//   0 system · 1 user · 2 log · 3 Bash · 4 Edit (2 files) · 5 Bash (running) · 6 text (streaming)
function codexRun() {
  const saved = [
    { type: 'system', subtype: 'init', session_id: 't', model: 'gpt-5', cwd: '/w', tools: ['Bash', 'Edit'] },
    userMsg('fix both'),
  ].map((e) => JSON.stringify(e))
  const after = [
    use('c1', 'Bash', { command: 'ls', description: 'ls' }), res('c1', 'a.txt\n'),
    use('f1', 'Edit', {
      type: 'fileChange', id: 'f1', status: 'completed',
      changes: [{ path: 'a.txt', kind: 'update', diff: '@@ -1 +1 @@\n-a\n+b\n' }, { path: 'b.txt', kind: 'add', diff: 'x\n' }],
    }), res('f1', ''),
  ].map((e) => JSON.stringify(e))
  const state = parseStreamLog([...saved, '[log:info] codex: thread resumed', ...after].join('\n'))
  for (const e of [
    use('c2', 'Bash', { command: 'make test', description: 'test' }),
    { type: 'tool_progress', tool_use_id: 'c2', elapsed_time_seconds: 3 },
    textStart(1), textDelta(1, 'Hel'),
  ]) applyStreamEvent(state, e)
  return state
}

const renderText = (md) => md

/** What StreamLog hands `entryMemo`, built from the real libs as StreamLog does. */
function viewOf(entries, over = {}) {
  const running = over.running ?? true
  const activity = turnActivity(entries, running)
  const subagents = subagentGroups(entries)
  const streamingTextIndex = entries.findLastIndex((e) => e.kind === 'text' && e.streaming)
  return {
    entries,
    running,
    locale: 'en',
    activity,
    blockOpen: activity.blocks.map(() => false),
    subagents,
    subagentFind: subagentFindHits(entries, subagents.childrenOf, '', false),
    thinkingHits: thinkingFindHits(entries, '', false),
    footers: turnFooters(entries, running),
    failureRows: failureRows(entries),
    expanded: {},
    copiedCmd: {},
    expandedCompacts: new Set(),
    expandedMessages: new Set(),
    streamingTextIndex,
    stepsSeq: undefined,
    thinkingOpened: () => false,
    quoteSets: undefined,
    fileListVersion: 0,
    promptPathsVersion: 0,
    renderText,
    renderSample: 'x',
    fileMatcher: undefined,
    pathChecker: undefined,
    runId: 'run-1',
    canOpenSubagent: true,
    ...over,
  }
}

/** The memo each entry rendered with: taken before a change, as Vue caches it. */
const memos = (v) => v.entries.map((e, i) => entryMemo(v, e, i))

/** Indices whose memo misses (re-render) on the next render with `after`. */
function missed(before, after) {
  return after.entries.map((_, i) => i).filter((i) => !(i < before.length && isMemoSame({ memo: before[i] }, entryMemo(after, after.entries[i], i))))
}

const all = (v) => v.entries.map((_, i) => i)

test('an unchanged view hits every entry, Claude and Codex', () => {
  for (const state of [claudeRun(), codexRun()]) {
    const v = viewOf(state.entries)
    assert.deepEqual(missed(memos(v), viewOf(state.entries)), [])
  }
})

test('every entry kind gets a dep list of the same length', () => {
  const lengths = new Set([claudeRun(), codexRun()].flatMap((s) => memos(viewOf(s.entries)).map((m) => m.length)))
  assert.equal(lengths.size, 1)
})

test('Claude: a streamed text chunk re-renders only the streaming entry', () => {
  const state = claudeRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, textDelta(0, 'king'))
  // The running block's header sits on the streaming entry itself (11).
  assert.deepEqual(missed(before, viewOf(state.entries)), [11])
})

test('Codex: a streamed text chunk re-renders the streaming entry and the running block header', () => {
  const state = codexRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, textDelta(1, 'lo'))
  // 2 carries the header, whose preview line is the growing text; the
  // two-file patch card (4) and the earlier command (3) stay cached.
  assert.deepEqual(missed(before, viewOf(state.entries)), [2, 6])
})

test('Codex: a running command\'s elapsed time re-renders only that card', () => {
  const state = codexRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, { type: 'tool_progress', tool_use_id: 'c2', elapsed_time_seconds: 4 })
  assert.deepEqual(missed(before, viewOf(state.entries)), [5])
})

test('Codex: a new entry re-renders it, the previous last entry and the rail neighbour', () => {
  const state = codexRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, use('c3', 'Read', { file_path: 'a.txt' }))
  const miss = missed(before, viewOf(state.entries))
  // 6 leaves `turn-step-last` and becomes a non-last `stream-entry`; 7 is new.
  assert.ok(miss.includes(6) && miss.includes(7), `missed ${miss}`)
  for (const i of [1, 3, 4]) assert.ok(!miss.includes(i), `${i} stays cached`)
})

test('a cut mark landing after a failed result re-renders the result and the mark', () => {
  const state = createStreamState()
  for (const e of [
    userMsg('go'),
    assistant([{ type: 'text', text: 'Working.' }]),
    { type: 'result', subtype: 'error_during_execution', is_error: true, errors: ['[ede_diagnostic] result_type=user'], duration_ms: 900 },
  ]) applyStreamEvent(state, e)
  const before = memos(viewOf(state.entries, { running: false }))
  applyStreamEvent(state, { type: '_puppeteer_turn_cut', reason: 'user', at: '2026-12-23T13:48:00Z' })
  // 2 result: now hidden behind the mark; 3 the mark: now carries the result's numbers.
  assert.deepEqual(missed(before, viewOf(state.entries, { running: false })), [2, 3])
})

test('a tool result attached in place re-renders its card', () => {
  const state = claudeRun()
  applyStreamEvent(state, use('b2', 'Bash', { command: 'make', description: 'build' }))
  const before = memos(viewOf(state.entries))
  const card = state.entries[12]
  applyStreamEvent(state, res('b2', 'built'))
  assert.equal(state.entries[12], card, 'same object, mutated')
  const miss = missed(before, viewOf(state.entries))
  assert.ok(miss.includes(12), `missed ${miss}`)
  for (const i of [3, 7]) assert.ok(!miss.includes(i), `${i} stays cached`)
})

test('per-index toggles re-render only their entry', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const before = memos(v)
  assert.deepEqual(missed(before, { ...v, expanded: { 3: true } }), [3])
  assert.deepEqual(missed(before, { ...v, expandedCompacts: new Set([7]) }), [7])
  assert.deepEqual(missed(before, { ...v, copiedCmd: { 3: true } }), [3])
  assert.deepEqual(missed(before, { ...v, expandedMessages: new Set([1]) }), [1])
})

test('a footer row re-renders when its times or its prompt change', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const before = memos(v)
  const f = v.footers.get(8)
  assert.ok(f)
  assert.deepEqual(missed(before, { ...v, footers: new Map([...v.footers, [8, { ...f, endedAt: 99 }]]) }), [8])
  assert.deepEqual(missed(before, { ...v, footers: new Map([...v.footers, [8, { ...f, promptAt: 0 }]]) }), [8])
})

test('quote cards of a prompt re-render with their quote set', () => {
  const E = claudeRun().entries
  E[1].quoteSet = 'qs'
  const v = viewOf(E, { quoteSets: new Map([['qs', { cards: [] }]]) })
  const before = memos(v)
  assert.deepEqual(missed(before, { ...v, quoteSets: new Map([['qs', { cards: [] }]]) }), [1])
})

test('a file list reload re-renders every entry; a path answer only the prompts', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const before = memos(v)
  assert.deepEqual(missed(before, { ...v, fileListVersion: 1 }), all(v))
  assert.deepEqual(missed(before, { ...v, promptPathsVersion: 1 }), [1, 9])
})

test('more sub-agent work re-renders its Agent card and its late mark', () => {
  const state = claudeRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, use('g1', 'Grep', { pattern: 'bug' }, 'a1'))
  const miss = missed(before, viewOf(state.entries))
  assert.ok(miss.includes(5) && miss.includes(10), `missed ${miss}`)
  for (const i of [3, 7]) assert.ok(!miss.includes(i), `${i} stays cached`)
})

test('find hits re-render only the card or thinking block they land in', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const before = memos(v)
  assert.deepEqual(missed(before, { ...v, subagentFind: new Map([[5, [10]]]) }), [5])
  assert.deepEqual(missed(before, { ...v, thinkingHits: new Set([2]) }), [2])
})

test('expand / fold all steps re-renders the thinking blocks it opens and only them', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const before = memos(v)
  assert.deepEqual(missed(before, { ...v, thinkingOpened: (e) => e === E[2] }), [2])
  assert.deepEqual(missed(before, { ...v, stepsSeq: 1 }), [2])
})

test('a language switch re-renders every entry', () => {
  const E = codexRun().entries
  const v = viewOf(E)
  assert.deepEqual(missed(memos(v), { ...v, locale: 'vi' }), all(v))
})

test('opening a block re-renders its header and its steps, nothing outside it', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  // 2 holds the header and the first step; 10 is a sub-agent step, folded in its card either way.
  assert.deepEqual(missed(memos(v), { ...v, blockOpen: [true, false] }), [2, 3, 4, 5, 6])
})

test('streamed text re-renders only the streaming entry', () => {
  const E = claudeRun().entries
  const before = memos(viewOf(E))
  // A delta replaces the entry (lib/streamPartials); the typewriter's frames live in StreamingText.vue.
  E[11] = { ...E[11], text: E[11].text + 'lo' }
  assert.deepEqual(missed(before, viewOf(E)), [11])
})

test('two views that differ only in how much text is typed give identical memos', () => {
  const v = viewOf(claudeRun().entries)
  assert.deepEqual(memos({ ...v, shownLength: 0 }), memos({ ...v, shownLength: 3 }))
})

test('the stream ending re-renders only that entry', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  assert.deepEqual(missed(memos(v), { ...v, streamingTextIndex: -1 }), [11])
})

test('StreamLog: the typewriter is out of memoView; the renderer sample is its own computed', () => {
  const log = readFileSync(new URL('../../components/StreamLog.vue', import.meta.url), 'utf8')
  const start = log.indexOf('const memoView = computed')
  const view = log.slice(start, log.indexOf('}))', start))
  assert.ok(start > 0 && !view.includes('shownLength') && !view.includes("renderText('x')"), view)
  assert.match(view, /renderSample: renderSample\.value/)
  assert.match(log, /const renderSample = computed\(\(\) => props\.renderText\('x'\)\)/)
  assert.match(log, /<StreamingText\b/)
  assert.doesNotMatch(log, /revealTick|displayText|shownLength/)
})

test('scanStart: the tool watcher resumes near what it saw, also in a new array that extends it; another or a shorter list from 0', () => {
  const a = Array.from({ length: 130 }, (_, i) => i)
  assert.equal(scanStart(null, 0, a), 0)
  assert.equal(scanStart(a, 120, a), 70)
  assert.equal(scanStart(a, 30, a), 0)
  assert.equal(scanStart(a.slice(0, 120), 120, a), 70)
  assert.equal(scanStart([-1, ...a], 120, a), 0)
  assert.equal(scanStart([], 0, a), 0)
  assert.equal(scanStart(a, 140, a), 0)
})

test('extendsSeen: StreamLog keeps its index-keyed state for the same or an extending array, resets it for a prepend, a jump or a swap', () => {
  const a = [{ id: 0 }, { id: 1 }, { id: 2 }]
  assert.equal(extendsSeen(a, 3, a), true)
  assert.equal(extendsSeen(a, 3, [...a, { id: 3 }]), true)
  assert.equal(extendsSeen(a, 3, [{ id: -1 }, ...a]), false)
  assert.equal(extendsSeen(a, 3, [{ id: 7 }, { id: 8 }, { id: 9 }]), false)
  assert.equal(extendsSeen(a, 3, [a[0], a[1], { id: 2 }]), false)
  assert.equal(extendsSeen(a, 3, a.slice(0, 2)), false)
  assert.equal(extendsSeen(null, 0, a), false)
})

test('openToolCards: another array of the same length re-reads every card from a fresh map', () => {
  const tool = (name, isError = false) => ({ kind: 'tool', id: name, name, input: {}, result: { content: '', is_error: isError } })
  const a = [{ kind: 'user', text: 'go' }, tool('Bash'), tool('Edit')]
  const open = openToolCards(null, 0, a, {})
  assert.deepEqual(open, { 1: false, 2: true })
  open[1] = true // the user opens the Bash card
  const b = [{ kind: 'user', text: 'go' }, tool('Bash'), tool('Read', true)]
  const next = openToolCards(a, a.length, b, open)
  assert.notEqual(next, open)
  assert.deepEqual(next, { 1: false, 2: true })
  // The same array growing in place keeps the user's toggle.
  b.push(tool('ExitPlanMode'))
  next[1] = true
  assert.equal(openToolCards(b, 3, b, next), next)
  assert.deepEqual(next, { 1: true, 2: true, 3: true })
})

test('openToolCards: a new array that extends the old one keeps toggles and opens new default cards; a prepend resets', () => {
  const tool = (name, isError = false) => ({ kind: 'tool', id: name, name, input: {}, result: { content: '', is_error: isError } })
  const a = [{ kind: 'user', text: 'go' }, tool('Bash'), tool('Edit')]
  const open = openToolCards(null, 0, a, {})
  open[1] = true // the user opens the Bash card
  // The side chat and "show later history" hand over a new array with the same entries first.
  const b = [...a, tool('Read', true), tool('Grep')]
  const next = openToolCards(a, a.length, b, open)
  assert.equal(next, open)
  assert.deepEqual(next, { 1: true, 2: true, 3: true, 4: false })
  // The same array shortened in place (a fold splices the tail) keeps them too.
  const d = [...b]
  d.splice(3)
  assert.equal(openToolCards(d, b.length, d, next), next)
  assert.deepEqual(next, { 1: true, 2: true, 3: true, 4: false })
  // "Show earlier history" puts entries in front: every old index now names another entry.
  const c = [tool('Glob'), ...b]
  const reset = openToolCards(b, b.length, c, next)
  assert.notEqual(reset, next)
  assert.deepEqual(reset, { 0: false, 2: false, 3: true, 4: true, 5: false })
})

test('the old last step loses its rail end when its block grows', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const blocks = v.activity.blocks.map((b, bi) => (bi === 0 ? { ...b, members: [...b.members, 7] } : b))
  // 6 goes from `turn-step turn-step-last` to `turn-step`; nothing else it reads changed.
  assert.deepEqual(missed(memos(v), { ...v, activity: { ...v.activity, blocks } }), [6])
})

test('a header\'s summary change re-renders only the header\'s entry', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const blocks = v.activity.blocks.map((b, bi) => (bi === 0 ? { ...b, errors: 1 } : b))
  assert.deepEqual(missed(memos(v), { ...v, activity: { ...v.activity, blocks } }), [2])
})

test('the narration fade re-renders the faded entry', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const blocks = v.activity.blocks.map((b, bi) => (bi === 1 ? { ...b, narration: [] } : b))
  assert.deepEqual(missed(memos(v), { ...v, activity: { ...v.activity, blocks } }), [11])
})

test('a late mark moving re-renders its old and new spot, not the rest', () => {
  const state = claudeRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, userMsg('third'))
  applyStreamEvent(state, use('r3', 'Read', { file_path: '/w/b.ts' }, 'a1'))
  const v = viewOf(state.entries)
  assert.deepEqual([...v.subagents.lateAt], [[13, 5]], 'the mark moved from 10 to 13')
  const miss = missed(before, v)
  assert.ok(miss.includes(10) && miss.includes(13), `missed ${miss}`)
  for (const i of [3, 7]) assert.ok(!miss.includes(i), `${i} stays cached`)
})

test('task progress on the Agent call re-renders the card and its late mark', () => {
  const state = claudeRun()
  const before = memos(viewOf(state.entries))
  applyStreamEvent(state, { type: 'system', subtype: 'task_progress', tool_use_id: 'a1', task_id: 'k', last_tool_name: 'Grep', usage: { tool_uses: 2 } })
  assert.deepEqual(missed(before, viewOf(state.entries)), [5, 10])
})

test('the run ending re-renders every entry once (stream-entry flag, markdown cache)', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  const miss = missed(memos(v), { ...v, running: false })
  assert.deepEqual(miss, all(v))
})

test('the markdown renderer finishing its load re-renders every entry, Claude and Codex', () => {
  // lib/markdown's renderText returns escaped text until markdown-it loads; its identity never changes.
  for (const state of [claudeRun(), codexRun()]) {
    const v = viewOf(state.entries)
    assert.deepEqual(missed(memos(v), { ...v, renderSample: '<p>x</p>\n' }), all(v))
  }
})

test('a new renderer, file matcher, path checker, run or open handler re-renders every entry', () => {
  const E = codexRun().entries
  const v = viewOf(E)
  const before = memos(v)
  for (const over of [{ renderText: (md) => md }, { fileMatcher: () => null }, { pathChecker: {} }, { runId: 'run-2' }, { canOpenSubagent: false }]) {
    assert.deepEqual(missed(before, { ...v, ...over }), all(v), Object.keys(over)[0])
  }
})

test('Zen hiding or showing entries re-renders only those entries, Claude and Codex', () => {
  for (const state of [claudeRun(), codexRun()]) {
    const v = viewOf(state.entries, { zenHidden: new Set([2, 3]) })
    const before = memos(v)
    assert.deepEqual(missed(before, { ...v, zenHidden: new Set([3, 4]) }), [2, 4])
    assert.deepEqual(missed(before, { ...v, zenHidden: undefined }), [2, 3])
  }
})

test('a new entries array re-renders only the entries that read other entries', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  // 5 Agent card (its children), 6 TaskCreate card (the task list), 10 late mark.
  assert.deepEqual(missed(memos(v), viewOf([...E])), [5, 6, 10])
})

test('entryFolded: sub-agent steps and the steps of a closed block fold', () => {
  const E = claudeRun().entries
  const v = viewOf(E)
  assert.deepEqual(all(v).filter((i) => entryFolded(v, i)), [2, 3, 4, 5, 6, 10, 11])
  const open = { ...v, blockOpen: [true, true] }
  assert.deepEqual(all(v).filter((i) => entryFolded(open, i)), [10])
})

test('entryStepClass: the last step of a block has no rail tail', () => {
  const v = viewOf(claudeRun().entries)
  assert.deepEqual([1, 2, 6, 11].map((i) => entryStepClass(v, i)), ['', 'turn-step', 'turn-step turn-step-last', 'turn-step turn-step-last'])
})

test('Codex: a question card re-renders when a message is pushed after it, in place', () => {
  const state = codexRun()
  applyStreamEvent(state, assistant([{ type: 'text', text: 'Which?\n- a' }]))
  state.entries[state.entries.length - 1].question = { questions: [{ title: 'Which?', options: ['a'] }] }
  const q = state.entries.length - 1
  applyStreamEvent(state, assistant([{ type: 'text', text: 'Going on meanwhile.' }]))
  const before = memos(viewOf(state.entries))
  state.entries.push({ kind: 'user', text: '> Which?\n\na' })
  assert.ok(missed(before, viewOf(state.entries)).includes(q))
})
