// Synthetic Claude fixture data for the Claude context window tests: invented
// run and session IDs, and the sanitized figures C1–C4 of the RT-37 brief. No
// real paths, prompts, transcripts or credentials. Each record comes in two
// forms: the full line the host writes to the run log, and the allowlisted
// subset it streams live to desktop and Remote Control.

export const OPUS = 'claude-opus-5-5'
export const SONNET = 'claude-sonnet-4-6'

export const C1 = { model: OPUS, tokens: 115511, limit: 400000, raw: '28.9', pct: 29 }
export const C2 = { model: OPUS, tokens: 142230, limit: 400000, raw: '35.6', pct: 36 }
export const C3 = { model: OPUS, tokens: 142230, limit: 1000000, raw: '14.2', pct: 14 }
export const C4 = { model: SONNET, tokens: 142230, limit: 200000, raw: '71.1', pct: 71 }
export const POST_COMPACT = 25701

export const init = (session, model = OPUS) => ({
  type: 'system', subtype: 'init', session_id: session, model, cwd: '/fixture/proj', tools: [], slash_commands: ['compact'],
})
/** A main-thread reply whose usage sums to `tokens`: the Claude occupancy path. */
export const usage = (id, tokens, model = OPUS) => ({
  type: 'assistant', parent_tool_use_id: null,
  message: {
    id, role: 'assistant', model, content: [{ type: 'text', text: 'Done.' }],
    usage: { input_tokens: 10, cache_creation_input_tokens: 0, cache_read_input_tokens: tokens - 15, output_tokens: 5 },
  },
})
/** The turn's cumulative accounting: never the occupancy when a reply carried usage. */
export const result = (input = 861731) => ({
  type: 'result', subtype: 'success', is_error: false, num_turns: 1, total_cost_usd: 0.42,
  usage: { input_tokens: input, output_tokens: 31, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 },
})
/** The full log line: `getContextUsage` fields as the host tags them, including the reserved buffer. */
export const record = ({ model, limit }, data = {}) => ({
  type: 'context_usage', engine: 'claude', model, totalTokens: 150000, maxTokens: limit,
  categories: { system_prompt: 9000, messages: 108000, autocompact_buffer: 33000 },
  mcpToolCount: 0, mcpTools: [], memoryFiles: { count: 0, tokens: 0 }, ...data,
})
/** What the host streams live for a Claude record that names its window (total null when unusable). */
export const live = ({ model, limit }, data = {}) =>
  ({ type: 'context_usage', engine: 'claude', model, maxTokens: limit, totalTokens: 150000, ...data })
export const compact = (post) => ({
  type: 'system', subtype: 'compact_boundary',
  compact_metadata: { trigger: 'manual', pre_tokens: 142230, ...(post ? { post_tokens: post } : {}) },
})
/** The /compact turn's own result: it reports no usage, so no fallback figure. */
export const compactResult = () => ({ ...result(), usage: { input_tokens: 0, output_tokens: 0, cache_read_input_tokens: 0, cache_creation_input_tokens: 0 } })
/** The record measured after the compaction (a sanitized figure near the next reply's usage). */
export const MEASURED = 88000
export const fork = (parentSession) => ({ type: '_puppeteer_fork', session_id: parentSession, transcript_path: null })

/** One measured Claude turn: init, the reply's usage, the result, then the window record. */
export const measuredTurn = (session, fixture, form = record) => [
  init(session, fixture.model), usage(`msg-${session}`, fixture.tokens, fixture.model), result(), form(fixture),
]

export const toNdjson = (events) => events.map((e) => JSON.stringify(e))
