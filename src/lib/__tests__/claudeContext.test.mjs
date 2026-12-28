// The Claude context window (RT-37): the window the engine reports replaces the
// model-name rule, scoped to the run and its actual model, live and in replay.
// The same ordered events go through the live fold (`foldCodexContext`) and the
// log parser (`parseStreamLogWindow`). Synthetic IDs, sanitized figures.
// Run: node --test src/lib/__tests__/claudeContext.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register('data:text/javascript,' + encodeURIComponent(`
  export async function resolve(spec, ctx, next) {
    if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
    return next(spec, ctx)
  }
`))
const { createCodexContext, foldCodexContext, mergeCodexHistory, reconcileCodexContext, isCodexContext } =
  await import('../codexContext.ts')
const { EMPTY_CLAUDE_WINDOW, mergeClaudeWindow, measuredAfterCompact, resolveClaudeLimit, claudeSourceLabel, isMeasuredLimit } =
  await import('../claudeContext.ts')
const { parseStreamLogWindow } = await import('../streamEvents.ts')
const { mergeContextModel } = await import('../contextLimits.ts')
const E = await import('./codexContextRuntime/claudeEvents.mjs')

const claudeRun = () => createCodexContext({ engine: 'claude' })
const live = (events, start = claudeRun()) => events.reduce(foldCodexContext, start)
const replay = (events, contextSelection) => parseStreamLogWindow(E.toNdjson(events), { contextSelection })
const t = (key) => `<${key}>`
/** A `<synthetic>` reply (an API error the CLI writes): it names no real model, whatever its usage. */
const synthetic = (tokens = 0) => ({
  type: 'assistant', parent_tool_use_id: null,
  message: { id: 'm-x', model: '<synthetic>', content: [], usage: { input_tokens: tokens, output_tokens: 0 } },
})
/** What the meter shows for a state, with the composer pick merged into the model like the app does. */
function shown(state, { tokens, pick = null, override } = {}) {
  const model = mergeContextModel(state.claude.model, pick)
  const limit = resolveClaudeLimit(state.claude, { model, override })
  const raw = tokens === undefined ? null : (tokens / limit.limit) * 100
  return {
    limit: limit.limit, source: limit.source, label: claudeSourceLabel(limit, t),
    ...(raw === null ? {} : { raw: raw.toFixed(1), pct: Math.min(100, Math.round(raw)) }),
  }
}

test('engine windows replace the name rule (C1–C4)', () => {
  for (const fixture of [E.C1, E.C2, E.C3, E.C4]) {
    const events = E.measuredTurn('sess-1', fixture)
    const expected = { limit: fixture.limit, source: 'session', label: '', raw: fixture.raw, pct: fixture.pct }
    assert.deepEqual(shown(live(events), { tokens: fixture.tokens }), expected, `live ${fixture.limit}`)
    const parsed = replay(events)
    assert.equal(parsed.contextTokens, fixture.tokens)
    assert.equal(isCodexContext(parsed.codexContext), false)
    assert.deepEqual(shown(parsed.codexContext, { tokens: parsed.contextTokens }), expected, `replay ${fixture.limit}`)
    // The live stream carries only the allowlisted subset; it reads the same.
    const streamed = live(E.measuredTurn('sess-1', fixture, E.live))
    assert.deepEqual(shown(streamed, { tokens: fixture.tokens }), expected)
  }
})

test('the reserved autocompact buffer is not subtracted from the window', () => {
  const state = live(E.measuredTurn('sess-1', E.C2))
  assert.deepEqual([shown(state).limit, shown(state).source], [400000, 'session'])
})

test('session outranks the [1m] name rule', () => {
  const state = live(E.measuredTurn('sess-1', E.C2))
  assert.equal(mergeContextModel(E.OPUS, 'opus[1m]'), `${E.OPUS}[1m]`)
  assert.deepEqual(shown(state, { pick: 'opus[1m]' }), { limit: 400000, source: 'session', label: '' })
  // C3 without a [1m] pick: the engine says 1M.
  assert.equal(shown(live(E.measuredTurn('sess-1', E.C3)), { pick: 'opus' }).limit, 1000000)
})

test('a pick alias before the first init gives the alias estimate, as the Controller bar asks', () => {
  assert.deepEqual(resolveClaudeLimit(EMPTY_CLAUDE_WINDOW, { model: mergeContextModel(null, 'opus') }),
    { limit: 400000, source: 'estimate' })
})

test('no record gives the name-rule estimate', () => {
  const events = [E.init('sess-1'), E.usage('m1', E.C2.tokens), E.result()]
  for (const state of [live(events), replay(events).codexContext]) {
    assert.deepEqual(shown(state, { tokens: E.C2.tokens }),
      { limit: 400000, source: 'estimate', label: '<run.infoBar.context.unmeasured>', raw: '35.6', pct: 36 })
    // With a [1m] pick before the first record.
    assert.deepEqual(shown(state, { tokens: E.C2.tokens, pick: 'opus[1m]' }),
      { limit: 1000000, source: 'estimate', label: '<run.infoBar.context.unmeasured>', raw: '14.2', pct: 14 })
  }
  assert.equal(shown(createCodexContext()).source, 'estimate')
})

test('unusable records leave the limit unchanged', () => {
  const unusable = [
    { maxTokens: undefined }, { maxTokens: null }, { maxTokens: 0 }, { maxTokens: -1 }, { maxTokens: 1.5 },
    { maxTokens: '400000' }, { maxTokens: 2 ** 53 }, { model: undefined }, { model: '' }, { model: '  ' },
  ].map((data) => E.record(E.C3, data))
  const starts = {
    session: E.measuredTurn('sess-1', E.C2),
    estimate: [E.init('sess-1'), E.usage('m1', E.C2.tokens), E.result()],
  }
  for (const [name, prefix] of Object.entries(starts)) {
    const before = live(prefix)
    const expected = shown(before)
    for (const bad of unusable) {
      assert.equal(foldCodexContext(before, bad), before, `${name}: ${JSON.stringify(bad)}`)
    }
    assert.deepEqual(shown(replay([...prefix, ...unusable]).codexContext), expected, `${name} replay`)
  }
})

test('model change drops the limit', () => {
  let state = live([...E.measuredTurn('sess-1', E.C2), E.init('sess-1', E.SONNET)])
  assert.deepEqual(shown(state, { tokens: E.C2.tokens }),
    { limit: 200000, source: 'estimate', label: '<run.infoBar.context.unmeasured>', raw: '71.1', pct: 71 })
  state = live([E.usage('m2', E.C4.tokens, E.SONNET), E.result(), E.record(E.C4)], state)
  assert.deepEqual(shown(state, { tokens: E.C4.tokens }), { limit: 200000, source: 'session', label: '', raw: '71.1', pct: 71 })
})

test('a late record for the old model is ignored', () => {
  const afterSwitch = [...E.measuredTurn('sess-1', E.C2), E.init('sess-1', E.SONNET)]
  const late = E.record(E.C2)
  for (const tail of [[late], [E.record(E.C4), late]]) {
    const events = [...afterSwitch, ...tail]
    const expected = tail.length === 1 ? 'estimate' : 'session'
    for (const state of [live(events), replay(events).codexContext]) {
      assert.deepEqual([shown(state).limit, shown(state).source], [200000, expected])
    }
  }
  // A late record for the same model stays valid: the window belongs to the model, not the turn.
  const sameModel = live([...E.measuredTurn('sess-1', E.C2), E.init('sess-1'), E.record(E.C3)])
  assert.equal(shown(sameModel).limit, 1000000)
})

test('fork marker and another run start on the estimate', () => {
  const parent = E.measuredTurn('sess-1', E.C2)
  for (const state of [live([...parent, E.fork('sess-1')]), replay([...parent, E.fork('sess-1')]).codexContext]) {
    assert.equal(state.claude, EMPTY_CLAUDE_WINDOW)
    assert.equal(shown(state).source, 'estimate')
  }
  const child = replay([...parent, E.fork('sess-1'), E.init('sess-2'), E.usage('m3', 1000)]).codexContext
  assert.deepEqual([shown(child).limit, shown(child).source], [400000, 'estimate'])
  // Another run's fresh state never sees run A's window.
  const runA = live(parent)
  assert.equal(mergeCodexHistory(createCodexContext(), claudeRun()).claude.window, null)
  assert.equal(shown(runA).source, 'session')
})

test('mergeClaudeWindow prefers newer live evidence', () => {
  const of = (fields) => ({ ...EMPTY_CLAUDE_WINDOW, ...fields })
  const opus = of({ model: E.OPUS, window: { model: E.OPUS, limit: 400000 } })
  const wide = of({ model: E.OPUS, window: { model: E.OPUS, limit: 1000000 } })
  const sonnet = of({ model: E.SONNET, window: null })
  assert.equal(mergeClaudeWindow(opus, wide), wide)
  assert.equal(mergeClaudeWindow(opus, sonnet), sonnet, 'the model changed live')
  assert.equal(mergeClaudeWindow(opus, EMPTY_CLAUDE_WINDOW), opus, 'a tail window survives a quiet live state')
  assert.equal(mergeClaudeWindow(opus, of({ model: E.OPUS, window: null })), opus)
  assert.deepEqual(mergeClaudeWindow(of({ model: null, window: opus.window }), of({ model: E.OPUS, window: null })),
    of({ model: E.OPUS, window: opus.window }))
  assert.equal(mergeClaudeWindow(sonnet, EMPTY_CLAUDE_WINDOW), sonnet)
  assert.equal(mergeClaudeWindow(EMPTY_CLAUDE_WINDOW, sonnet), sonnet)
  // Through the RT-36 merge, on its Claude early return too.
  const history = replay(E.measuredTurn('sess-1', E.C2), { engine: 'claude' }).codexContext
  const quiet = live([E.init('sess-1')])
  const merged = shown(mergeCodexHistory(history, quiet))
  assert.deepEqual([merged.limit, merged.source], [400000, 'session'])
  assert.equal(shown(mergeCodexHistory(history, live([E.init('sess-1', E.SONNET)]))).source, 'estimate')
})

test('engine switch drops the Claude window', () => {
  const claude = live(E.measuredTurn('sess-1', E.C2))
  const codex = reconcileCodexContext(claude, { engine: 'codex' })
  assert.equal(codex.claude, EMPTY_CLAUDE_WINDOW)
  const back = reconcileCodexContext(codex, { engine: 'claude' })
  assert.equal(shown(back).source, 'estimate')
  // A Codex state ignores Claude records and inits.
  const fromCodex = live([E.record(E.C2), E.init('sess-2')], createCodexContext({ engine: 'codex' }))
  assert.equal(fromCodex.claude, EMPTY_CLAUDE_WINDOW)
  // A repeated selection keeps the same reference (RT-36 identity).
  assert.equal(reconcileCodexContext(claude, { engine: 'claude' }), claude)
})

test('override policy', () => {
  const state = live(E.measuredTurn('sess-1', E.C2))
  assert.deepEqual(shown(state, { tokens: E.C2.tokens, override: '300000' }),
    { limit: 300000, source: 'override', label: '<run.infoBar.context.override>', raw: '47.4', pct: 47 })
  for (const ignored of ['', '0', '-5', 'abc', '1.5', 0, null, undefined, 'Infinity']) {
    assert.deepEqual([shown(state, { override: ignored }).limit, shown(state, { override: ignored }).source],
      [400000, 'session'], JSON.stringify(ignored))
  }
})

test('compact keeps the window', () => {
  const before = live(E.measuredTurn('sess-1', E.C2))
  for (const boundary of [E.compact(), E.compact(E.POST_COMPACT)]) {
    assert.equal(foldCodexContext(before, boundary).claude.window, before.claude.window)
  }
  const parsed = replay([...E.measuredTurn('sess-1', E.C2), E.compact(E.POST_COMPACT)])
  assert.deepEqual([parsed.contextTokens, parsed.contextStale], [E.POST_COMPACT, true])
  assert.deepEqual(shown(parsed.codexContext, { tokens: parsed.contextTokens }),
    { limit: 400000, source: 'session', label: '', raw: '6.4', pct: 6 })
})

test('record totalTokens is never occupancy', () => {
  const parsed = replay(E.measuredTurn('sess-1', E.C2))
  assert.equal(E.record(E.C2).totalTokens, 150000)
  assert.equal(parsed.contextTokens, E.C2.tokens)
  // A record alone, before any usage, gives no occupancy.
  assert.equal(replay([E.init('sess-1'), E.record(E.C2)]).contextTokens, 0)
})

test('a state without an init does not adopt a late record over the log model', () => {
  // Merge: the live part saw only a late Opus record; the log ends on Sonnet.
  const history = replay([...E.measuredTurn('sess-1', E.C2), E.init('sess-1', E.SONNET)]).codexContext
  const lateOnly = live([E.live(E.C2)])
  const merged = mergeCodexHistory(history, lateOnly)
  assert.deepEqual([shown(merged).limit, shown(merged).source], [200000, 'estimate'])
  // A tail that starts after the Sonnet init: Sonnet's own record still wins over the late Opus one.
  const tail = replay([E.record(E.C2), E.usage('m-s', E.C4.tokens, E.SONNET), E.result(), E.record(E.C4)])
  assert.deepEqual(resolveClaudeLimit(tail.codexContext.claude, { model: E.SONNET, reported: E.SONNET }),
    { limit: 200000, source: 'session' })
  // Only the late record in the tail: the newer Sonnet reply keeps it from applying, with or without a live model.
  const early = replay([E.record(E.C2), E.usage('m-s', E.C4.tokens, E.SONNET)])
  assert.deepEqual(resolveClaudeLimit(early.codexContext.claude, { model: E.SONNET, reported: E.SONNET }),
    { limit: 200000, source: 'estimate' })
  // Without a live model the estimate follows the newest reply (Sonnet), not the caller's Opus.
  assert.deepEqual(resolveClaudeLimit(early.codexContext.claude, { model: E.OPUS, reported: null }),
    { limit: 200000, source: 'estimate' })
})

test('replaying Claude, then Codex, then Claude drops the Claude window like live does', () => {
  const codexInit = { type: 'system', subtype: 'init', session_id: 'th-x', model: 'gpt-6.2-sol', contextStreamId: 'cs-x' }
  const events = [...E.measuredTurn('sess-1', E.C2), codexInit, E.init('sess-1')]
  for (const selection of [{ engine: 'claude' }, undefined]) {
    assert.equal(replay(events, selection).codexContext.claude.window, null, JSON.stringify(selection))
  }
  assert.equal(live(events).claude.window, null)
})

test('a tail without an init is scoped by the newest main-thread reply', () => {
  // The tail starts after a Sonnet init: a late Opus record, then Sonnet replies.
  const sonnetTurn = [E.record(E.C2), E.usage('m-s', E.C4.tokens, E.SONNET), E.result()]
  // Neither a subagent on Opus nor a synthetic reply names the run's model, even one carrying usage.
  const subagent = { ...E.usage('m-sub', 5000), parent_tool_use_id: 'tool-1' }
  for (const events of [sonnetTurn, [...sonnetTurn, subagent, synthetic(), synthetic(5000)]]) {
    for (const state of [live(events), replay(events).codexContext]) {
      // Not the late Opus window: an estimate, from the Sonnet reply.
      assert.deepEqual(resolveClaudeLimit(state.claude, { model: E.OPUS, reported: null }), { limit: 200000, source: 'estimate' })
      assert.equal(state.claude.reply, E.SONNET)
      // A later late Opus record is not Sonnet's window either; Sonnet's own record is.
      const later = foldCodexContext(state, E.record(E.C2))
      assert.equal(later.claude.window, state.claude.window)
      assert.deepEqual(resolveClaudeLimit(foldCodexContext(later, E.record(E.C4)).claude, { model: E.SONNET, reported: null }),
        { limit: 200000, source: 'session' })
    }
  }
  // A live init still decides: it outranks the tail's reply.
  const state = live(sonnetTurn)
  assert.deepEqual(resolveClaudeLimit(state.claude, { model: E.OPUS, reported: E.OPUS }), { limit: 400000, source: 'session' })
  // The live reply is newer than the tail's when merged.
  const merged = mergeCodexHistory(replay(sonnetTurn).codexContext, live([E.usage('m-o', 1000)]))
  assert.equal(merged.claude.reply, E.OPUS)
  assert.deepEqual(resolveClaudeLimit(merged.claude, { model: E.OPUS }), { limit: 400000, source: 'session' })
})

test('a CLI transcript without an init estimates from the newest reply, not the engine name', () => {
  // A synced CLI transcript: replies with no parent_tool_use_id, no init, no record.
  const cliReply = (id, tokens, model) => {
    const reply = E.usage(id, tokens, model)
    delete reply.parent_tool_use_id
    return reply
  }
  const events = [cliReply('m1', 1000, E.SONNET), cliReply('m2', 294600, E.OPUS)]
  for (const state of [live(events), replay(events).codexContext]) {
    assert.equal(state.claude.reply, E.OPUS)
    // Desktop falls back to the engine name, the Controller to nothing.
    for (const model of [mergeContextModel('claude', E.OPUS), mergeContextModel(null, null)]) {
      assert.deepEqual(resolveClaudeLimit(state.claude, { model, reported: null }), { limit: 400000, source: 'estimate' }, model)
    }
    // A [1m] pick still names the 1M window.
    for (const model of [mergeContextModel('claude', 'opus[1m]'), mergeContextModel(null, 'opus[1m]')]) {
      assert.deepEqual(resolveClaudeLimit(state.claude, { model }), { limit: 1000000, source: 'estimate' }, model)
    }
    // The model the live stream reported outranks the tail's reply; the override outranks both.
    assert.deepEqual(resolveClaudeLimit(state.claude, { model: E.SONNET, reported: E.SONNET }), { limit: 200000, source: 'estimate' })
    assert.deepEqual(resolveClaudeLimit(state.claude, { model: 'claude', override: '500000' }), { limit: 500000, source: 'override' })
  }
  // An init in view keeps the caller's model, whatever the replies name.
  const withInit = live([E.init('sess-1', E.SONNET), cliReply('m3', 1000, E.OPUS)])
  assert.deepEqual(resolveClaudeLimit(withInit.claude, { model: E.SONNET }), { limit: 200000, source: 'estimate' })
})

test('a record measured after /compact gives a fresh reading until the next reply', () => {
  const compacted = [...E.measuredTurn('sess-1', E.C2), E.init('sess-1'), E.compact(E.POST_COMPACT), E.compactResult()]
  const measured = [...compacted, E.record(E.C2, { totalTokens: E.MEASURED })]
  // The parser keeps the meter's figure; the readers put the measurement over it.
  const parsed = replay(measured)
  assert.deepEqual([parsed.contextTokens, parsed.contextStale], [E.POST_COMPACT, true])
  assert.equal(measuredAfterCompact(parsed.codexContext.claude), E.MEASURED)
  for (const state of [live(measured), parsed.codexContext]) {
    assert.equal(state.claude.compacted.tokens, E.MEASURED)
    assert.deepEqual([shown(state).limit, shown(state).source], [400000, 'session'])
  }
  assert.deepEqual(shown(parsed.codexContext, { tokens: E.MEASURED }),
    { limit: 400000, source: 'session', label: '', raw: '22.0', pct: 22 })
  // The next reply measures again: today's computation.
  const next = replay([...measured, E.init('sess-1'), E.usage('m3', 30000)])
  assert.deepEqual([next.contextTokens, next.contextStale, next.codexContext.claude.compacted], [30000, false, null])
  // A synthetic reply names no real model: the measurement stays.
  for (const state of [live([...measured, synthetic(5000)]), replay([...measured, synthetic(5000)]).codexContext]) {
    assert.equal(measuredAfterCompact(state.claude), E.MEASURED)
  }
  // A second /compact starts over: stale until its own record.
  const again = replay([...measured, E.compact(20000)])
  assert.deepEqual([again.contextTokens, again.contextStale], [20000, true])

  // The live form carries the total too.
  const streamed = live([...compacted, E.live(E.C2, { totalTokens: E.MEASURED })])
  assert.equal(streamed.claude.compacted.tokens, E.MEASURED)
  // Stays stale: a record before the compacting turn's result, one for another model, or an unusable total or window.
  const boundary = [...E.measuredTurn('sess-1', E.C2), E.compact(E.POST_COMPACT)]
  const stale = {
    'before the result': [...boundary, E.record(E.C2, { totalTokens: E.MEASURED }), E.compactResult()],
    'another model': [...boundary, E.compactResult(), E.record(E.C4, { totalTokens: E.MEASURED })],
    'unusable totalTokens': [...boundary, E.compactResult(), E.record(E.C2, { totalTokens: 1.5 }), E.record(E.C2, { totalTokens: null })],
    // The host streams no record without a usable window, so the log's copy does not measure either.
    'unusable maxTokens': [...boundary, E.compactResult(), E.record(E.C2, { totalTokens: E.MEASURED, maxTokens: null }),
      E.record(E.C2, { totalTokens: E.MEASURED, maxTokens: 0 })],
    'live form without a total': [...boundary, E.compactResult(), E.live(E.C2, { totalTokens: null })],
  }
  for (const [name, events] of Object.entries(stale)) {
    const p = replay(events)
    assert.deepEqual([p.contextTokens, p.contextStale], [E.POST_COMPACT, true], name)
    assert.equal(measuredAfterCompact(p.codexContext.claude), null, name)
    assert.equal(live(events).claude.compacted.tokens, null, name)
  }
  // A fork starts its own run, a Codex phase ends the Claude one: the measurement does not carry over.
  assert.equal(live([...measured, E.fork('sess-1')]).claude.compacted, null)
  const codexInit = { type: 'system', subtype: 'init', session_id: 'th-x', model: 'gpt-6.2-sol', contextStreamId: 'cs-x' }
  for (const state of [live([...measured, codexInit]), replay([...measured, codexInit]).codexContext]) {
    assert.equal(state.claude.compacted, null)
  }
})

test('a measurement after /compact stops at another model\'s init', () => {
  const measured = [...E.measuredTurn('sess-1', E.C2), E.compact(E.POST_COMPACT), E.compactResult(), E.record(E.C2, { totalTokens: E.MEASURED })]
  const switched = [...measured, E.init('sess-1', E.SONNET)]
  for (const state of [live(switched), replay(switched).codexContext]) assert.equal(state.claude.compacted, null)
  const parsed = replay(switched)
  assert.deepEqual([parsed.contextTokens, parsed.contextStale], [E.POST_COMPACT, true])
  // The same model's next init keeps it, also in a tail that starts at the boundary (no init before it).
  const tail = [E.compact(E.POST_COMPACT), E.compactResult(), E.record(E.C2, { totalTokens: E.MEASURED }), E.init('sess-1')]
  for (const events of [[...measured, E.init('sess-1')], tail]) {
    assert.equal(measuredAfterCompact(replay(events).codexContext.claude), E.MEASURED)
  }
})

test('a tail\'s measurement after /compact does not survive a live init for another model', () => {
  const tail = replay([...E.measuredTurn('sess-1', E.C2), E.compact(E.POST_COMPACT), E.compactResult(),
    E.record(E.C2, { totalTokens: E.MEASURED })]).codexContext
  assert.equal(measuredAfterCompact(mergeCodexHistory(tail, live([E.init('sess-1', E.SONNET)])).claude), null)
  // The same model live keeps it.
  assert.equal(measuredAfterCompact(mergeCodexHistory(tail, live([E.init('sess-1')])).claude), E.MEASURED)
  assert.equal(measuredAfterCompact(mergeClaudeWindow(tail.claude, EMPTY_CLAUDE_WINDOW)), E.MEASURED)
})

test('only an override or a reported window is a limit the meter divides by (FU-55)', () => {
  assert.equal(isMeasuredLimit({ limit: 400000, source: 'session' }), true)
  assert.equal(isMeasuredLimit({ limit: 123000, source: 'override' }), true)
  assert.equal(isMeasuredLimit({ limit: 400000, source: 'estimate' }), false)
  assert.equal(isMeasuredLimit(null), false)
  assert.equal(isMeasuredLimit(undefined), false)
  // What resolveClaudeLimit gives before any record is the estimate.
  assert.equal(isMeasuredLimit(resolveClaudeLimit(EMPTY_CLAUDE_WINDOW, { model: 'claude-opus-5-5' })), false)
})
