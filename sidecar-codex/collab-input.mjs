// A Codex collab call (spawnAgent, sendInput, wait…) as the Claude-shaped
// `Task` the frontend's agent card and the app's routing recorder
// (`runs/routing/record/codex.rs`) read. For a spawn the input also says what
// the main agent asked for (`model`, `effort`, like Claude's `Agent` call) and
// the result what the new agent runs on (`tool_use_result`, like Claude's).
//
// The routing policy asks the agent to start a delegated task with its kind,
// `[review] …` or `[implement] rework: …`. That marker is copied from the
// prompt to the description, so the recorder reads the kind as it does for
// Claude; no other prompt text goes there (a routing row never holds a prompt).

const MARKER = /^\s*(\[[A-Za-z][\w-]{0,31}\])(\s*rework\s*:)?/i

// Codex sends "" for a model the agent did not name (multi-agent v1).
const named = (value) => (typeof value === 'string' && value.trim() ? value.trim() : undefined)

// `[kind]` or `[kind] rework:` at the start of a prompt, else ''.
export function promptMarker(prompt) {
  const m = typeof prompt === 'string' ? MARKER.exec(prompt) : null
  if (!m) return ''
  return m[2] ? `${m[1]} rework:` : m[1]
}

function collabDescription(item) {
  const who = (item.receiverThreadIds ?? []).join(', ')
  return [item.tool, item.model, who].filter(Boolean).join(' · ')
}

// A spawn made by a sub-agent's thread is not the main agent's: its card
// stays, `nested` tells the recorder to skip it. The item is foreign when its
// notification names another thread (as `ownThread` in main.mjs) or, for a
// v1 collab call, when its `senderThreadId` is not the session's thread.
export function markForeign(params, sessionThread) {
  const item = params.item
  const source = params.threadId ?? params.thread_id
  const sender = item?.senderThreadId
  const foreign = (source != null && source !== sessionThread) || (sender && sessionThread && sender !== sessionThread)
  return item && foreign ? { ...item, nested: true } : item
}

// Lines a sub-agent's thread makes (its item/completed) carry
// `foreign_thread: true`, as Claude's carry `parent_tool_use_id` (Codex gives
// no spawning tool-use id per thread): the app does not count them as the main
// turn's progress (runs/sidecar.rs is_main_turn_activity), so a late one
// cannot reopen a finished turn.
export function createForeignLines(out) {
  let foreign = false
  return {
    out: (line) => out(foreign ? { ...line, foreign_thread: true } : line),
    // `emit` is synchronous: every line it writes is the foreign thread's.
    run(isForeign, emit) {
      foreign = isForeign
      try { emit() } finally { foreign = false }
    },
  }
}

const nestedOf = (item) => (item.nested ? { nested: true } : {})

export function collabTaskInput(item) {
  const input = { subagent_type: item.tool, description: collabDescription(item), prompt: item.prompt || undefined, ...nestedOf(item) }
  if (item.tool !== 'spawnAgent') return input
  const marker = promptMarker(item.prompt)
  if (marker) input.description = `${marker} ${input.description}`
  return { ...input, model: named(item.model), effort: named(item.reasoningEffort) }
}

// A finished spawn: its status, the model / effort the new agent runs on and
// its thread. Other collab calls only talk to an agent already running: a
// `wait` (v1) carries a finished agent's final message, so the last line of it
// naming `Verdict:` goes to the recorder (a check's verdict), per thread; no
// other message text. None: null.
export function collabToolUseResult(item) {
  if (item.tool === 'spawnAgent') {
    return { status: item.status, resolvedModel: named(item.model), effort: named(item.reasoningEffort), thread: item.receiverThreadIds?.[0] }
  }
  const agents = {}
  for (const [thread, state] of Object.entries(item.agentsStates ?? {})) {
    const line = String(state?.message ?? '').split('\n').findLast((l) => l.includes('Verdict:'))
    if (line) agents[thread] = { status: state.status, verdict_line: line.trim() }
  }
  return Object.keys(agents).length ? { agents } : null
}

// The card's result: each agent's status and message, as Codex reports them.
export function collabResult(item) {
  const states = Object.entries(item.agentsStates ?? {})
    .map(([thread, st]) => `${thread}: ${st?.status ?? 'unknown'}${st?.message ? ` — ${st.message}` : ''}`)
  return { content: states.join('\n'), isError: item.status === 'failed', useResult: collabToolUseResult(item) }
}

// Multi-agent v2 reports a spawn as a `subAgentActivity` item of kind
// `started`, with only what the new agent runs on: no prompt (v2 encrypts it)
// and nothing the main agent asked for. Its `agentPath` is the plain
// `task_name`; the recorder reads the kind from it. Other kinds: no card.
export function activityTaskInput(item) {
  if (item.kind !== 'started') return null
  const description = ['spawnAgent', named(item.model), named(item.agentPath)].filter(Boolean).join(' · ')
  return { subagent_type: 'spawnAgent', description, agent_path: named(item.agentPath), runtime: 'v2', ...nestedOf(item) }
}

export function activityToolUse(item) {
  const input = activityTaskInput(item)
  return input && { name: 'Task', input }
}

// The v2 spawn's result, shaped like a v1 spawn's.
export function activityToolUseResult(item) {
  if (item.kind !== 'started') return null
  return { status: 'completed', resolvedModel: named(item.model), effort: named(item.reasoningEffort), thread: named(item.agentThreadId) }
}

// The card's result: nothing to show, the spawn's `tool_use_result`.
export function activityResult(item) {
  return { content: '', isError: false, useResult: activityToolUseResult(item) }
}
