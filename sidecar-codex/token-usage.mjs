// Codex token-usage breakdowns, shared by the main turn's usage (index.mjs)
// and the sub-agents' (agent-usage.mjs).

// A codex TokenUsageBreakdown as { input, cached, output }, or null when it has
// no counts. Field names vary between codex versions (camelCase since the
// app-server v2 protocol, snake_case before), so probe both.
export function tokenBreakdown(raw) {
  if (!raw || typeof raw !== 'object') return null
  const u = raw.usage || raw.token_usage || raw.total_token_usage || raw
  let found = false
  const num = (...keys) => {
    for (const k of keys) if (typeof u[k] === 'number') { found = true; return u[k] }
    return 0
  }
  const b = {
    input: num('inputTokens', 'input_tokens'),
    cached: num('cachedInputTokens', 'cached_input_tokens', 'cache_read_input_tokens'),
    output: num('outputTokens', 'output_tokens'),
  }
  return found ? b : null
}
export const addTokens = (a, b) => ({ input: a.input + b.input, cached: a.cached + b.cached, output: a.output + b.output })
export const subTokens = (a, b) => ({
  input: Math.max(a.input - b.input, 0),
  cached: Math.max(a.cached - b.cached, 0),
  output: Math.max(a.output - b.output, 0),
})

// Map a breakdown onto the Claude `usage` shape that the Rust drain reads.
// codex's `inputTokens` INCLUDES the cached portion; Claude keeps non-cached
// input and cache_read apart, so subtract. `reasoningOutputTokens` is a part of
// `outputTokens` already (codex's own blended total doesn't add it), so it is
// not added again. Returns null when nothing usable.
export function mapCodexUsage(b) {
  if (!b) return null
  const usage = {
    input_tokens: Math.max(b.input - b.cached, 0),
    output_tokens: b.output,
    cache_creation_input_tokens: 0,
    cache_read_input_tokens: b.cached,
  }
  if (!usage.input_tokens && !usage.output_tokens && !usage.cache_read_input_tokens) return null
  return usage
}
