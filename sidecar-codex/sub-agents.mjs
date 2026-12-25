// Which Codex agent asks for permission. A collabAgentToolCall item (from any
// thread, so nested sub-agents too) names the threads it hands work to and the
// model they run; an approval request names the thread that asks. The
// `_puppeteer_permission_request` then carries the same `agent_id` Claude's
// sidecar sends (null for the main agent) plus `agent_name` (the sub-agent's
// model, null when unknown).
//
// Approval params carrying `threadId` is not proven by any schema in the repo,
// so attribution is defensive: only a non-empty threadId other than the
// session's own counts as a sub-agent; anything else reads as the main agent.
// The map lives as long as the sidecar process, which is one per session.

const LABEL_MAX = 64
// Control and format characters (bidi marks included) and quotes go: the model
// string comes from the app-server and is shown inside a permission prompt.
const LABEL_DROP = /[\p{Cc}\p{Cf}"'`\u201C\u201D\u201E\u201F\u2018\u2019\u201A\u201B\u00AB\u00BB\u2039\u203A]/gu

// A sub-agent's display name from its model, or null when nothing is left.
export function agentLabel(model) {
  if (typeof model !== 'string') return null
  // Whitespace first, so a newline or tab still separates words.
  const chars = [...model.replace(/\s+/g, ' ').replace(LABEL_DROP, '').replace(/ {2,}/g, ' ').trim()]
  if (!chars.length) return null
  return chars.length > LABEL_MAX ? chars.slice(0, LABEL_MAX - 1).join('') + '\u2026' : chars.join('')
}

export function createSubAgents() {
  const labels = new Map() // sub-agent thread id → its model, or null

  return {
    note(msg) {
      if (msg?.method !== 'item/started' && msg?.method !== 'item/completed') return
      const item = msg.params?.item
      if (item?.type !== 'collabAgentToolCall') return
      for (const id of item.receiverThreadIds ?? []) {
        // A later item without a model keeps the name already known.
        if (typeof id === 'string' && id) labels.set(id, agentLabel(item.model) || labels.get(id) || null)
      }
    },
    of(params, mainThreadId) {
      const id = typeof params?.threadId === 'string' ? params.threadId : ''
      if (!id || !mainThreadId || id === mainThreadId) return { agent_id: null, agent_name: null }
      return { agent_id: id, agent_name: labels.get(id) ?? null }
    },
    // A sub-agent's error is a warning of the run, not its failure: the
    // broker would keep a `_puppeteer_error` as the run's unresolved error.
    warning(threadId, text) {
      const name = labels.get(threadId)
      return `⚠ Codex sub-agent${name ? ` (${name})` : ''}: ${text}`
    },
  }
}
