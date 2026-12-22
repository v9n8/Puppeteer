// Which Puppeteer MCP tools Codex may run without its own approval, as
// `-c mcp_servers.*` overrides for mcp-config.mjs. Under `approval_policy =
// never` (Auto, Plan) Codex refuses every MCP tool that needs approval without
// asking anyone, and in Ask / acceptEdits it asks for read-only tools too.
// Codex 0.179.0 honours a per-tool `approval_mode = "approve"` in every policy.

/**
 * The read-only tool names of sidecar-mcp, else none. sidecar-mcp sits beside
 * this folder in every bundle, but `codex_sidecar_path` may start this sidecar
 * from a folder of its own: then the read tools ask as before, instead of the
 * whole sidecar failing to load.
 */
export async function loadReadTools(url = new URL('../sidecar-mcp/lib/tool-access.mjs', import.meta.url), warn = (m) => console.error(m)) {
  try {
    const { READ_TOOLS } = await import(url)
    if (!(READ_TOOLS instanceof Set)) throw new Error('it has no READ_TOOLS set')
    return READ_TOOLS
  } catch (e) {
    warn(`Puppeteer read tools will ask for approval: their list did not load (${e.message})`)
    return new Set()
  }
}

const READ_TOOLS = await loadReadTools()

// The built-in server as with_builtin_puppeteer (src-tauri/src/commands/mcp.rs)
// builds it. A user server that happens to be named `puppeteer` lacks these env
// keys and keeps its own behaviour.
export function isBuiltinPuppeteer(name, cfg) {
  return name === 'puppeteer' && cfg?.type === 'stdio' &&
    typeof cfg.env?.PUPPETEER_DB_PATH === 'string' && typeof cfg.env?.PUPPETEER_MCP_DISABLED_GROUPS === 'string'
}

/** One `tools.<tool>.approval_mode="approve"` per read-only tool of the built-in server; none for any other server. */
export function readToolApprovalArgs(name, cfg, readTools = READ_TOOLS) {
  if (!isBuiltinPuppeteer(name, cfg)) return []
  return [...readTools].flatMap((tool) => ['-c', `mcp_servers.${name}.tools.${tool}.approval_mode="approve"`])
}

// The broker gates every gh call (read allowed, write asks in Puppeteer's own
// modal, token denied), so Codex must not refuse or ask first.
export const githubApprovalArgs = (prefix) => ['-c', `${prefix}.default_tools_approval_mode="approve"`]
