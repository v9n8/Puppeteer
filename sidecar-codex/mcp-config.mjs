// ── centrally-managed MCP servers → codex `-c mcp_servers.*` overrides ─────
// PUPPETEER_CODEX_MCP is the resolved Record<name, config>. Rust forwards stdio and
// streamable HTTP servers to Codex. We turn each into TOML config override flags
// placed BEFORE 'app-server'.
//
// The config carries no secrets (it ends up on codex's command line). An HTTP
// server with secret headers (and the conductor) is pointed at the app's
// loopback proxy, which adds them; its config names only the env var that holds
// the run's proxy credential (`env_http_headers`, e.g. `X-Puppeteer-Proxy` →
// `PUPPETEER_PROXY_TOKEN`), which codex inherits from this sidecar. A stdio
// server that needs it (the built-in Google server) gets it the same way:
// `env_vars` names the variables codex forwards from its own env.

import { githubApprovalArgs, readToolApprovalArgs } from './mcp-tool-approvals.mjs'

// Per-call MCP tool timeout. The broker sets MCP_TOOL_TIMEOUT (ms) above the
// conductor's longest `session_wait`; Codex's own default (~60s) would cut a
// blocking wait short. Applied to every server, matching Claude's global env.
const MCP_TOOL_TIMEOUT_SEC = (() => {
  const ms = Number(process.env.MCP_TOOL_TIMEOUT)
  return Number.isFinite(ms) && ms > 0 ? Math.ceil(ms / 1000) : null
})()

/** `env_http_headers` of a server: header → env var name, invalid entries dropped. */
function envHeaderRefs(refs) {
  const out = {}
  if (!refs || typeof refs !== 'object' || Array.isArray(refs)) return out
  for (const [header, name] of Object.entries(refs)) {
    if (/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(header) && typeof name === 'string' && /^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) out[header] = name
  }
  return out
}

/** `env_vars` of a stdio server: valid env var names only. */
function envVarNames(names) {
  return Array.isArray(names) ? names.filter((n) => typeof n === 'string' && /^[A-Za-z_][A-Za-z0-9_]*$/.test(n)) : []
}

// Escape a string as a TOML basic string: wrap in double quotes, escape
// backslash and double-quote (and control chars codex would choke on).
function tomlString(s) {
  const escaped = String(s)
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    .replace(/\n/g, '\\n')
    .replace(/\r/g, '\\r')
    .replace(/\t/g, '\\t')
  return `"${escaped}"`
}

function tomlKey(s) {
  return tomlString(s)
}

// TOML array of strings: ["a","b"]
function tomlStringArray(arr) {
  return `[${arr.map(tomlString).join(',')}]`
}

// TOML inline table of string values: {KEY="val",KEY2="val2"}
function tomlInlineTable(obj) {
  const parts = Object.entries(obj).map(([k, v]) => `${tomlKey(k)}=${tomlString(v)}`)
  return `{${parts.join(',')}}`
}

function envNamePart(s) {
  const cleaned = String(s).replace(/[^A-Za-z0-9_]/g, '_').replace(/^_+|_+$/g, '')
  return (cleaned || 'SERVER').toUpperCase()
}

export function buildMcpConfig() {
  const raw = process.env.PUPPETEER_CODEX_MCP
  const env = { ...process.env }
  // Keep the resolved secret bundle in the Node sidecar only; Codex receives the
  // specific config/env it needs below.
  delete env.PUPPETEER_CODEX_MCP
  delete env.PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS
  delete env.PUPPETEER_CODEX_SEED_FRAMING
  delete env.PUPPETEER_CODEX_INSTRUCTIONS
  delete env.PUPPETEER_CODEX_SEED_STYLE
  delete env.PUPPETEER_CODEX_GH_MCP
  if (!raw) return { args: [], env }
  let servers
  try {
    servers = JSON.parse(raw)
  } catch {
    return { args: [], env }
  }
  if (!servers || typeof servers !== 'object') return { args: [], env }
  const args = []
  let serverIndex = 0
  for (const [name, cfg] of Object.entries(servers)) {
    const currentServerIndex = serverIndex++
    if (!cfg || typeof cfg !== 'object') continue
    // Shared per-server knobs (only for transports we forward below).
    const isHttp = (cfg.type === 'http' || cfg.type === 'streamable_http') && cfg.url
    const headers = cfg.headers
    const forwarded = (cfg.type === 'stdio' && cfg.command) || isHttp
    if (forwarded) {
      const timeoutSec = Number(cfg.tool_timeout_sec) > 0 ? Number(cfg.tool_timeout_sec) : MCP_TOOL_TIMEOUT_SEC
      if (timeoutSec) args.push('-c', `mcp_servers.${name}.tool_timeout_sec=${timeoutSec}`)
      if (typeof cfg.default_tools_approval_mode === 'string' && cfg.default_tools_approval_mode) {
        args.push('-c', `mcp_servers.${name}.default_tools_approval_mode=${tomlString(cfg.default_tools_approval_mode)}`)
      }
    }
    if (cfg.type === 'stdio' && cfg.command) {
      args.push('-c', `mcp_servers.${name}.command=${tomlString(cfg.command)}`)
      if (Array.isArray(cfg.args) && cfg.args.length) {
        args.push('-c', `mcp_servers.${name}.args=${tomlStringArray(cfg.args)}`)
      }
      if (cfg.env && typeof cfg.env === 'object' && Object.keys(cfg.env).length) {
        args.push('-c', `mcp_servers.${name}.env=${tomlInlineTable(cfg.env)}`)
      }
      const envVars = envVarNames(cfg.env_vars)
      if (envVars.length) args.push('-c', `mcp_servers.${name}.env_vars=${tomlStringArray(envVars)}`)
      args.push(...readToolApprovalArgs(name, cfg))
      continue
    }

    if (isHttp) {
      args.push('-c', `mcp_servers.${name}.url=${tomlString(cfg.url)}`)
      const headerEnvRefs = envHeaderRefs(cfg.env_http_headers)
      if (headers && typeof headers === 'object') {
        let i = 0
        for (const [header, value] of Object.entries(headers)) {
          const envName = `PUPPETEER_MCP_HTTP_${envNamePart(name)}_${currentServerIndex}_${i++}`
          env[envName] = String(value)
          headerEnvRefs[header] = envName
        }
      }
      if (Object.keys(headerEnvRefs).length) {
        args.push('-c', `mcp_servers.${name}.env_http_headers=${tomlInlineTable(headerEnvRefs)}`)
      }
    }
  }
  return { args, env }
}

export function addGithubMcp(config, github, used) {
  const args = [...config.args, ...(github?.args ?? [])]
  const server = github?.server
  if (!server) return { args, env: config.env }

  // A user server with the same name may have incompatible transport settings.
  let name = 'puppeteer_github'
  for (let suffix = 2; used.has(name); suffix++) name = `puppeteer_github_${suffix}`
  const prefix = `mcp_servers.${name}`
  args.push(
    '-c', `${prefix}.command=${tomlString(server.command)}`,
    '-c', `${prefix}.args=${tomlStringArray(server.args)}`,
    '-c', `${prefix}.env_vars=${tomlStringArray(server.env_vars)}`,
  )
  if (MCP_TOOL_TIMEOUT_SEC) args.push('-c', `${prefix}.tool_timeout_sec=${MCP_TOOL_TIMEOUT_SEC}`)
  args.push(...githubApprovalArgs(prefix))
  return { args, env: { ...config.env, PUPPETEER_CODEX_GH_MCP: name } }
}
