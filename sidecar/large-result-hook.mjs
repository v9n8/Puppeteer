// Large MCP results (CA-37): an MCP tool that answers with a huge text fills the
// session's context with it, on every later call of the session. Over a limit,
// the model gets a short preview and the path of a file that holds the whole
// result, which it can read in parts when it needs them. The idea of cutting a
// large tool response down to a preview plus a saved file comes from another
// open-source agent app (Apache-2.0); this code is written for Puppeteer.
//
// Off unless the broker sets PUPPETEER_MCP_RESULT_LIMIT (characters), and never
// for a side task (noTools): index.mjs. Only MCP tools: the CLI's own tools
// (Bash, Read, …) keep their output as it is, since the CLI relies on it.
//
// The files go to the run's `mcp-results/` folder, which the app names in
// PUPPETEER_MCP_RESULTS_DIR (absolute; it knows where the run's data lives).
// Without it: `<project>/.puppeteer/runs/<run id>/mcp-results/`, built from the
// broker's env. Never from the tool's input; deleting the run deletes them.

import { mkdir, writeFile } from 'node:fs/promises'
import { isAbsolute, join } from 'node:path'

// The CLI compares a matcher made only of letters, digits, `_` and `|` as an
// exact tool name, so a bare `mcp__` would match no tool: this is a pattern.
export const MCP_MATCHER = 'mcp__.*'
export const PREVIEW_CHARS = 2000

// The text the model would get from an MCP tool's response, or undefined for a
// shape this hook leaves alone (an image or resource block, an unknown object).
export function resultText(response) {
  if (typeof response === 'string') return response
  if (Array.isArray(response)) {
    if (!response.every((b) => b?.type === 'text' && typeof b.text === 'string')) return undefined
    return response.map((b) => b.text).join('\n')
  }
  if (response && typeof response === 'object' && 'content' in response) return resultText(response.content)
  return undefined
}

// The hook's options from the broker's env, or undefined when it is off.
export function largeMcpResultOptions(env) {
  const maxChars = Number.parseInt(env.PUPPETEER_MCP_RESULT_LIMIT, 10)
  if (!(maxChars > 0)) return undefined
  const given = env.PUPPETEER_MCP_RESULTS_DIR
  if (given && isAbsolute(given)) return { dir: given, maxChars }
  if (!env.PUPPETEER_PROJECT_PATH || !env.PUPPETEER_RUN_ID) return undefined
  return { dir: join(env.PUPPETEER_PROJECT_PATH, '.puppeteer', 'runs', env.PUPPETEER_RUN_ID, 'mcp-results'), maxChars }
}

// `hooks` plus a `PostToolUse` hook on MCP tools that cuts a result longer than
// `maxChars` and saves the whole of it under `dir`.
export function withLargeMcpResults(hooks, { dir, maxChars }) {
  const limit = async (input) => {
    if (!String(input?.tool_name ?? '').startsWith('mcp__')) return {}
    const text = resultText(input.tool_response)
    if (text === undefined || text.length <= maxChars) return {}
    // A file name from the call id, kept to safe characters.
    const id = String(input.tool_use_id ?? '').replace(/[^A-Za-z0-9_-]/g, '') || `result-${Date.now()}`
    const path = join(dir, `${id}.txt`)
    try {
      await mkdir(dir, { recursive: true })
      await writeFile(path, text)
    } catch (e) {
      // Without the file the preview would point at nothing: keep the whole result.
      process.stderr.write(`[large-result-hook] could not save ${input.tool_name}'s result: ${e?.message ?? e}\n`)
      return {}
    }
    const shown = text.slice(0, PREVIEW_CHARS)
    const note = `[Result cut: ${text.length} characters, ${shown.length} shown. Full result: ${path}]`
    return { hookSpecificOutput: { hookEventName: 'PostToolUse', updatedToolOutput: `${shown}\n…\n${note}` } }
  }
  return { ...hooks, PostToolUse: [...(hooks?.PostToolUse ?? []), { matcher: MCP_MATCHER, hooks: [limit] }] }
}
