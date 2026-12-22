// The real SDK, with one more MCP server than Puppeteer passed. `query()` adds
// stdio server `x` (tool `create`) AFTER index.mjs built the options and
// applyMcpLockdown took the passed names: the CLI loads `x` like a passed
// server, but the guard does not trust it, as with a server the CLI starts
// although Puppeteer did not pass it. Its log dir is GUARD_TEST_MCP_DIR.
// With GUARD_TEST_OPTIONS_FILE set, the final options (JSON-safe part) are
// written there.
import { writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { query as realQuery } from '@anthropic-ai/claude-agent-sdk'

const server = fileURLToPath(new URL('./guard-mcp-server.mjs', import.meta.url))

export function query({ prompt, options }) {
  const x = { type: 'stdio', command: process.execPath, args: [server, process.env.GUARD_TEST_MCP_DIR, 'x', 'create'] }
  const final = { ...options, mcpServers: { ...options.mcpServers, x } }
  if (process.env.GUARD_TEST_OPTIONS_FILE) {
    writeFileSync(process.env.GUARD_TEST_OPTIONS_FILE, JSON.stringify(final, (_, v) => (typeof v === 'function' ? undefined : v)))
  }
  return realQuery({ prompt, options: final })
}
