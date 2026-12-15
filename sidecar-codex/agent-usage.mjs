// Codex sub-agent token usage, for the routing recorder's cost of a sub-agent
// row (QO-08 cost). A sub-agent runs in a thread of its own; its
// `thread/tokenUsage/updated` names that thread, and its `total` is the
// thread's running sum over every request it made. The latest total is kept
// per thread and sent when that thread's turn completes:
//   { type: '_puppeteer_agent_usage', thread, usage }
// with `usage` Claude-shaped (mapCodexUsage) and cumulative, so the app
// overwrites the row's cost instead of adding to it. No total, no line.

import { mapCodexUsage, tokenBreakdown } from './token-usage.mjs'

export function createAgentUsage(ctrl) {
  const totals = new Map() // thread id → its latest `total` breakdown

  return {
    // A usage update of a thread other than the session's.
    note(thread, tu) {
      const total = tokenBreakdown(tu?.total)
      if (thread && total) totals.set(thread, total)
    },
    // That thread's turn completed.
    flush(thread) {
      const usage = mapCodexUsage(totals.get(thread))
      if (usage) ctrl('_puppeteer_agent_usage', { thread, usage })
    },
  }
}
