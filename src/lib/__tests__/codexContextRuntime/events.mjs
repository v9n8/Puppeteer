// Synthetic fixture data for the Codex context runtime test: invented run,
// account, thread and stream IDs, and sanitized context-window figures.
// No real paths, prompts, transcripts or credentials. The same event objects
// are fed to every surface (desktop live, reopened history, remote desktop and
// the phone Controller).

export const PROJECT = 'proj-fx'
export const SOL = 'gpt-6.2-sol'
export const ASTRA = 'gpt-6.2-astra'
/** A model no catalog lists: its limit can only come from the session or an override. */
export const NOVA = 'gpt-6.2-nova'
export const ACCT_A = 'acct-a'
export const ACCT_B = 'acct-b'

export const FIXTURE_A = { tokens: 112660, limit: 475000, usage: 1281731, raw: '23.7', pct: 24 }
export const FIXTURE_B = { tokens: 92238, limit: 475000, usage: 861731, raw: '19.4', pct: 19 }

export const init = (thread, stream, model = SOL) =>
  ({ type: 'system', subtype: 'init', session_id: thread, model, contextStreamId: stream })
export const scope = (ctx, seq) => ({
  type: 'context_usage', engine: 'codex', accountId: ctx.account, threadId: ctx.thread, model: ctx.model ?? SOL,
  streamId: ctx.stream, seq, turnId: ctx.turn ?? 'turn-1', phase: 'scope', totalTokens: null, maxTokens: null,
})
export const sample = (ctx, seq, totalTokens, maxTokens) =>
  ({ ...scope(ctx, seq), phase: 'sample', totalTokens, maxTokens })
export const compact = (ctx, seq) => ({
  type: 'system', subtype: 'compact_boundary', contextStreamId: ctx.stream, seq, threadId: ctx.thread,
  turnId: ctx.turn ?? 'turn-1', compact_metadata: { trigger: 'manual' },
})
export const assistant = (id, text, model = SOL) =>
  ({ type: 'assistant', message: { id, role: 'assistant', model, content: [{ type: 'text', text }] } })
/** Codex's cumulative turn accounting: never a context measurement. */
export const result = (input, model = SOL) => ({
  type: 'result', subtype: 'success', is_error: false, model, num_turns: 1,
  usage: { input_tokens: input, output_tokens: 0 },
})
export const fork = (parentThread) => ({ type: '_puppeteer_fork', session_id: parentThread, transcript_path: null })

/** One measured Codex turn: init, scope, assistant reply, sample, then the cumulative result. */
export function measuredTurn(ctx, fixture) {
  return [
    init(ctx.thread, ctx.stream, ctx.model ?? SOL),
    scope(ctx, 1),
    assistant(`msg-${ctx.thread}`, 'Done.', ctx.model ?? SOL),
    sample(ctx, 2, fixture.tokens, fixture.limit),
    result(fixture.usage, ctx.model ?? SOL),
  ]
}

/** Catalog rows as the host's model cache holds them (`codex debug models` projection). */
export const CATALOG = {
  [ACCT_A]: [
    { value: SOL, label: 'Sol', context_window: 500000, max_context_window: 872000, effective_context_window_percent: 95 },
    { value: ASTRA, label: 'Astra', context_window: 272000 },
    { value: NOVA, label: 'Nova' },
  ],
  // Same model ID, another account, another default.
  [ACCT_B]: [{ value: SOL, label: 'Sol', context_window: 400000 }],
}

export const toNdjson = (events) => events.map((e) => JSON.stringify(e))
