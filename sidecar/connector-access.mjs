// claude.ai connectors at `read` access (MCP settings: "Read only"). Such a
// connector's tool runs only when the session's own `mcpServerStatus()`, asked
// for that very call, lists it as `readOnly: true` and not `destructive: true`.
// Anything else is denied: annotations missing or false, a tool not in the
// list, a server not connected, no answer in time, an error. A server still
// connecting is polled for a few seconds first.
//
// The app marks a `read` connector inside its run entry with RUN_ACCESS_KEY
// (`mcp_discovery/connectors.rs`), so start and resume carry it alike; the
// key is stripped here before the SDK sees the map (it is not a CLI field).
// The check runs in a `PreToolUse` hook (every permission mode, subagents too;
// `onFailure: 'block'`, so a hook that fails blocks the call) and in the
// permission callback when there is one. A run with no `read` connector gets
// neither, and the very same map.
//
// Known limits: a new level applies from the next sidecar spawn; the resource
// tools (`ReadMcpResourceTool` …) are reads and stay allowed; the model is not
// told ahead which tools are blocked, only when it calls one.

export const RUN_ACCESS_KEY = 'puppeteer_access'
export const CONNECTOR_CHECK_MS = 5_000
const POLL_MS = 250

// How the CLI spells a server or tool inside `mcp__<server>__<tool>`.
const plain = (s) => String(s).replace(/[^A-Za-z0-9_-]/g, '_')

// `servers` without RUN_ACCESS_KEY in any entry, and the names whose entry had
// it set to anything but `full` (fail closed: a typo reads as `read`).
export function takeConnectorAccess(servers) {
  const readServers = new Set()
  if (!servers || typeof servers !== 'object' || Array.isArray(servers)) return { servers, readServers }
  const out = {}
  for (const [name, entry] of Object.entries(servers)) {
    if (!entry || typeof entry !== 'object' || !Object.hasOwn(entry, RUN_ACCESS_KEY)) {
      out[name] = entry
      continue
    }
    const { [RUN_ACCESS_KEY]: access, ...rest } = entry
    if (access !== 'full') readServers.add(name)
    out[name] = rest
  }
  return { servers: out, readServers }
}

const reasons = {
  readOnly: (server) => `Puppeteer allows only read-only tools of the claude.ai connector "${server}", and this tool is not marked read-only by the connector. Do not retry; tell the user they can change this connector's access in Puppeteer's MCP settings.`,
  notConnected: (server, status) => `The claude.ai connector "${server}" is not connected in this session (${status}), so Puppeteer cannot check that this tool is read-only. Do not retry; tell the user. Its access can be changed in Puppeteer's MCP settings.`,
  stillConnecting: (server) => `The claude.ai connector "${server}" is still connecting, so Puppeteer could not check yet that this tool is read-only. Try again in a moment.`,
  checkFailed: (server) => `Puppeteer could not check that this tool of the claude.ai connector "${server}" is read-only, so it is blocked. Tell the user; they can change this connector's access in Puppeteer's MCP settings.`,
}

// The `read` connector a call goes to, or null. Fail closed: either the CLI's
// own word for the server (`mcp_server.name`) or the tool prefix naming one is
// enough, so a name the CLI spells unlike the run key cannot let a write tool
// through. The verdict then needs the prefix to match that same server.
function connectorOf(toolName, provenance, readServers) {
  if (typeof provenance?.name === 'string' && readServers.has(provenance.name)) return provenance.name
  const name = String(toolName ?? '')
  for (const server of readServers) if (name.startsWith(`mcp__${plain(server)}__`)) return server
  return null
}

// `ask()`'s answer, or a rejection once `ms` passed without one.
function answerWithin(ask, ms) {
  let timer
  const late = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('no answer in time')), ms) })
  return Promise.race([Promise.resolve().then(ask), late]).finally(() => clearTimeout(timer))
}

const isReadOnly = (tool) => tool?.annotations?.readOnly === true && tool?.annotations?.destructive !== true

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

// `null` when the call may go ahead (not a `read` connector's tool, or one its
// server marks read-only now), else the reason to deny it. `status` is the
// session's `mcpServerStatus`; nothing is asked for any other server.
export async function readOnlyVerdict(toolName, provenance, readServers, status, { waitMs = CONNECTOR_CHECK_MS, pollMs = POLL_MS } = {}) {
  const server = connectorOf(toolName, provenance, readServers)
  if (server === null) return null
  const prefix = `mcp__${plain(server)}__`
  const name = String(toolName ?? '')
  // A tool whose name no longer says its server cannot be matched to the list.
  if (!name.startsWith(prefix)) return reasons.readOnly(server)
  const bare = name.slice(prefix.length)
  const deadline = Date.now() + waitMs
  for (;;) {
    let list
    try {
      list = await answerWithin(status, Math.max(deadline - Date.now(), 1))
    } catch {
      return reasons.checkFailed(server)
    }
    const entry = Array.isArray(list) ? list.find((s) => s?.name === server) : undefined
    if (entry?.status === 'connected' && Array.isArray(entry.tools)) {
      const same = entry.tools.filter((t) => typeof t?.name === 'string' && (t.name === bare || plain(t.name) === bare))
      return same.length && same.every(isReadOnly) ? null : reasons.readOnly(server)
    }
    if (entry && entry.status !== 'connected' && entry.status !== 'pending') return reasons.notConnected(server, String(entry.status))
    const left = deadline - Date.now()
    if (left <= 0) return reasons.stillConnecting(server)
    await sleep(Math.min(pollMs, left))
  }
}

// Adds the check to `options` when `readServers` is not empty. `getQuery()`
// returns the session's query (asked at call time: it does not exist yet here).
export function applyConnectorAccess(options, readServers, getQuery, waitMs = CONNECTOR_CHECK_MS) {
  if (!readServers?.size) return
  const status = () => {
    const query = getQuery?.()
    if (typeof query?.mcpServerStatus !== 'function') throw new Error('no session to ask')
    return query.mcpServerStatus()
  }
  // Never throws: an unexpected error denies the call like a failed check.
  const check = async (toolName, provenance) => {
    try {
      return await readOnlyVerdict(toolName, provenance, readServers, status, { waitMs })
    } catch {
      return reasons.checkFailed(connectorOf(toolName, provenance, readServers) ?? 'unknown')
    }
  }

  const hook = async (input) => {
    const reason = await check(input?.tool_name, input?.mcp_server)
    if (!reason) return {}
    return { hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: reason } }
  }
  options.hooks = { ...options.hooks, PreToolUse: [...(options.hooks?.PreToolUse ?? []), { matcher: 'mcp__.*', onFailure: 'block', hooks: [hook] }] }

  const ask = options.canUseTool
  if (typeof ask === 'function') {
    options.canUseTool = async (toolName, input, opts) => {
      const reason = await check(toolName, opts?.mcpServer)
      return reason ? { behavior: 'deny', message: reason } : ask(toolName, input, opts)
    }
  }
}
