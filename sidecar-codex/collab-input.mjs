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

export function collabTaskInput(item) {
  const input = { subagent_type: item.tool, description: collabDescription(item), prompt: item.prompt || undefined }
  if (item.tool !== 'spawnAgent') return input
  const marker = promptMarker(item.prompt)
  if (marker) input.description = `${marker} ${input.description}`
  return { ...input, model: named(item.model), effort: named(item.reasoningEffort) }
}

// A finished spawn: its status, the model / effort the new agent runs on and
// its thread. Other collab calls only talk to an agent already running: null.
export function collabToolUseResult(item) {
  if (item.tool !== 'spawnAgent') return null
  return { status: item.status, resolvedModel: named(item.model), effort: named(item.reasoningEffort), thread: item.receiverThreadIds?.[0] }
}

// Multi-agent v2 reports a spawn as a `subAgentActivity` item of kind
// `started`, with only what the new agent runs on: no prompt (v2 encrypts it)
// and nothing the main agent asked for. Its `agentPath` is the plain
// `task_name`; the recorder reads the kind from it. Other kinds: no card.
export function activityTaskInput(item) {
  if (item.kind !== 'started') return null
  const description = ['spawnAgent', named(item.model), named(item.agentPath)].filter(Boolean).join(' · ')
  return { subagent_type: 'spawnAgent', description, agent_path: named(item.agentPath), runtime: 'v2' }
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
