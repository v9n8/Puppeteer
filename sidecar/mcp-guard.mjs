// MCP lockdown: a Claude run loads and calls only the MCP servers Puppeteer
// passed in `options.mcpServers`. Without it the CLI also loads servers Puppeteer
// does not manage: the account's claude.ai connectors, `~/.claude.json` user and
// local scope, a project's `.mcp.json`, plugin servers and agent frontmatter.
//
// Two walls:
// - `strictMcpConfig` makes the CLI ignore every MCP config but the one passed;
// - a `PreToolUse` hook (and the permission callback, when there is one) denies
//   an MCP tool unless its server is one Puppeteer passed. The CLI tells where
//   a tool's server came from (`mcp_server.source`); a passed server is
//   `dynamic` (or `sdk`, in-process). Anything else, or no source at all (an
//   older CLI), is denied: trust is keyed on the source, never on the name.
//   A CLI that gives no source at all gets every MCP tool denied, Puppeteer's
//   own servers included; that block is reported apart (`no_provenance`) so
//   the session can say to update the CLI.
//   The built-in resource tools name their server in `tool_input.server`
//   instead: a read of a server not passed, or of one the init listed from
//   another source, is denied; a list of every server's resources too, once
//   a server not passed is loaded. Hooks run in every permission mode,
//   `bypassPermissions` included.
//
// Each block is reported to the app as
//   { "type": "_puppeteer_mcp_blocked", server, source, reason }
// reason `call` (a tool call was denied), `no_provenance` (denied because the
// CLI did not say where the tool's server came from) or `loaded` (the CLI still
// started a server that was not passed — e.g. a managed policy one; its tools
// stay denied).
// `server` is untrusted text from the config that declared it.
//
// A claude.ai connector the user set to `read` access gets one more check on
// top (connector-access.mjs): its run entry's access key is stripped here, and
// its tools run only when the session marks them read-only.

import { applyConnectorAccess, takeConnectorAccess } from './connector-access.mjs'

const PASSED_SOURCES = new Set(['dynamic', 'sdk'])

// CLI switches any settings file can set through `env`, even mid-session.
// Bare mode (CLAUDE_CODE_SIMPLE) skips the guard's hook: on the real CLI a
// server not passed then ran (test-guard-cli.mjs). Safe mode drops every MCP
// server, Puppeteer's too; no prefix would strip `mcp__<server>__` from tool
// names, past the hook's matcher. Every run with the lockdown pins them off
// (run-settings.mjs).
export const GUARD_ENV = {
  CLAUDE_CODE_SIMPLE: '0',
  CLAUDE_CODE_SAFE_MODE: '0',
  CLAUDE_AGENT_SDK_MCP_NO_PREFIX: '0',
}

export const MCP_BLOCKED_REASON =
  'This MCP server is not managed by Puppeteer, so its tools cannot be used in this session. Add it in Puppeteer\'s MCP settings to use it.'

export const MCP_NO_PROVENANCE_REASON =
  'This Claude CLI does not report which MCP server a tool comes from, so Puppeteer cannot tell its own servers from others and blocks every MCP tool. Update the Claude CLI to use MCP tools.'

// The server part of `mcp__<server>__<tool>`, for the report only.
function serverOfTool(toolName) {
  const rest = String(toolName).slice('mcp__'.length)
  const end = rest.indexOf('__')
  return end > 0 ? rest.slice(0, end) : rest
}

// Built-in tools that list or read a connected server's resources.
const RESOURCE_TOOLS = ['ListMcpResourcesTool', 'ReadMcpResourceTool', 'ReadMcpResourceDirTool']

// Like `mcpCallVerdict`, for the resource tools: `null` when the call may go
// ahead (not a resource tool, or a passed server's resources), `{ server,
// source }` to report, or `{ server: null }` (a list of every server while one
// not passed is loaded: deny, nothing new to report). `untrusted` is the names
// the init listed from a source other than a passed one.
export function resourceCallVerdict(toolName, toolInput, allowed, untrusted) {
  if (!RESOURCE_TOOLS.includes(toolName)) return null
  const server = toolInput?.server
  if (server === undefined && toolName === 'ListMcpResourcesTool') return untrusted.size ? { server: null } : null
  if (typeof server === 'string' && allowed.has(server) && !untrusted.has(server)) return null
  return { server: typeof server === 'string' ? server : 'unknown', source: 'unknown' }
}

// `null` when the call may go ahead (not an MCP tool, or a passed server's);
// else `{ server, source }` to report, with `noProvenance: true` when the CLI
// did not say where the server came from. `provenance` is the CLI's
// `{ name, source }` for the tool's server; `allowed` the passed server names.
export function mcpCallVerdict(toolName, provenance, allowed) {
  const isMcp = provenance != null || String(toolName ?? '').startsWith('mcp__')
  if (!isMcp) return null
  if (typeof provenance?.name !== 'string' || typeof provenance?.source !== 'string') {
    return { server: serverOfTool(toolName ?? ''), source: 'unknown', noProvenance: true }
  }
  if (PASSED_SOURCES.has(provenance.source) && allowed.has(provenance.name)) return null
  return { server: provenance.name, source: provenance.source }
}

// Locks `options` down and returns `onMessage(message)`, which reports the
// servers a `system/init` lists beyond the passed ones. `send` writes one
// control message to the broker; `getQuery()` returns the session's query.
export function applyMcpLockdown(options, send, getQuery) {
  const { servers, readServers } = takeConnectorAccess(options.mcpServers)
  if (servers) options.mcpServers = servers
  options.strictMcpConfig = true
  const allowed = new Set(Object.keys(options.mcpServers ?? {}))
  const report = ({ server, source }, reason) => {
    try { send({ type: '_puppeteer_mcp_blocked', server, source, reason }) } catch { /* the deny still holds */ }
  }

  // Filled from the init (below), before any tool call.
  const untrusted = new Set()
  // The call's verdict; a server to report is reported here.
  const verdictOf = (toolName, toolInput, provenance) => {
    const verdict = resourceCallVerdict(toolName, toolInput, allowed, untrusted) ?? mcpCallVerdict(toolName, provenance, allowed)
    if (verdict?.server != null) report(verdict, verdict.noProvenance ? 'no_provenance' : 'call')
    return verdict
  }
  const denyReason = (verdict) => (verdict.noProvenance ? MCP_NO_PROVENANCE_REASON : MCP_BLOCKED_REASON)

  const guard = async (input) => {
    const verdict = verdictOf(input?.tool_name, input?.tool_input, input?.mcp_server)
    if (!verdict) return {}
    return { hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: denyReason(verdict) } }
  }
  const matcher = ['mcp__.*', ...RESOURCE_TOOLS].join('|')
  options.hooks = { ...options.hooks, PreToolUse: [...(options.hooks?.PreToolUse ?? []), { matcher, hooks: [guard] }] }

  const ask = options.canUseTool
  if (typeof ask === 'function') {
    options.canUseTool = async (toolName, input, opts) => {
      const verdict = verdictOf(toolName, input, opts?.mcpServer)
      if (!verdict) return ask(toolName, input, opts)
      return { behavior: 'deny', message: denyReason(verdict) }
    }
  }

  applyConnectorAccess(options, readServers, getQuery)

  // A server is reported once per session, however many inits list it.
  const seen = new Set()
  return (message) => {
    if (message?.type !== 'system' || message.subtype !== 'init' || !Array.isArray(message.mcp_servers)) return
    for (const entry of message.mcp_servers) {
      const name = typeof entry?.name === 'string' ? entry.name : ''
      // `source` is absent on CLIs that predate it: the name alone decides then.
      const source = typeof entry?.source === 'string' ? entry.source : undefined
      if (allowed.has(name) && (source === undefined || PASSED_SOURCES.has(source))) continue
      untrusted.add(name)
      const key = `${name}\u0000${source ?? ''}`
      if (seen.has(key)) continue
      seen.add(key)
      report({ server: name, source: source ?? 'unknown' }, 'loaded')
    }
  }
}
