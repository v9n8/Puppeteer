// Thinking with text (TR-01). By default the CLI sends thinking blocks with an
// empty text (only the signature), so the chat had nothing to show. Asking for
// summarized thinking gives the block its text back.
//
// The options are fixed before the CLI starts, so the SDK's per-model info is
// not there yet; this table copies the CLI's own model support instead, like the
// effort table in effort-levels.mjs. The models below have no adaptive thinking (it
// starts at Opus 4.6); every other model — newer ids, family aliases, the
// engine default — gets it.
const NO_ADAPTIVE_MODELS = [
  'claude-opus-4-0', 'claude-opus-4-1', 'claude-opus-4-5',
  'claude-sonnet-4-0', 'claude-sonnet-4-5', 'claude-haiku-4-5',
]

// `canonicalModel`: the bare model name (effort-levels.mjs `canonicalClaudeModel`).
export function supportsAdaptiveThinking(canonicalModel) {
  const m = String(canonicalModel || '')
  return !m.startsWith('claude-3-') && !NO_ADAPTIVE_MODELS.includes(m)
}

// A side task (noTools) keeps its own short setup. `settings` is merged, not
// replaced: the AGENTS.md switch (claudeMdOnly) may already sit there. A model
// without adaptive thinking gets no `thinking` key — the SDK only sends the
// display choice together with a thinking type — and keeps its default. The CLI
// switches to `fallbackModel` with the same options, so both models must take it.
// `canonical`: model id → bare model name (effort-levels.mjs `canonicalClaudeModel`).
export function applyThinking(options, opts, canonical) {
  if (opts?.noTools === true) return
  options.settings = { ...(options.settings || {}), showThinkingSummaries: true }
  const models = [options.model, options.fallbackModel]
  if (models.every((m) => supportsAdaptiveThinking(canonical(m)))) {
    options.thinking = { type: 'adaptive', display: 'summarized' }
  }
}
