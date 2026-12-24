#!/usr/bin/env node
// Claude model list: the rows the CLI's `/model` picker offers for one account, read
// with the SDK's `supportedModels()`. No model call: the prompt stream never yields;
// the SDK starts the CLI and the list is answered once it has initialized.
//
// Like the MCP probe it reads no user / project / local settings (`settingSources: []`):
// the list is decided by the account's login and plan, not by a settings file.
//
// Run by the app (`commands::claude_model_list`) with the run's env: CLAUDE_CONFIG_DIR of
// the account (none for the global profile), PUPPETEER_CLAUDE_PATH when set.
//   node model-list.mjs [cwd]
//
// Prints one JSON line per row, then a `done` line; on failure one `error` line and
// exit 1. A line holds only the row's id, the id it resolves to and its display name.
//
//   {"type":"model","value":"opus","resolved":"claude-opus-5-5","name":"Opus 5.5"}
//   {"type":"done","count":1}
//   {"type":"error","error":"…"}
//
// Env (tests): PUPPETEER_MODEL_LIST_TIMEOUT_MS (default 45000) the hard limit.

import { query } from '@anthropic-ai/claude-agent-sdk'
import { pathToFileURL } from 'node:url'

const TIMEOUT_MS = Number(process.env.PUPPETEER_MODEL_LIST_TIMEOUT_MS ?? 45_000)
const TEXT_CAP = 200

// Write the lines, then exit once they are out: on macOS a pipe is written
// asynchronously, so an exit right after `write` could cut the output.
function finish(lines, code) {
  process.stdout.write(lines.map((l) => JSON.stringify(l) + '\n').join(''), () => process.exit(code))
}

// Ids and names come from the CLI: one line, capped.
function text(value) {
  return typeof value === 'string' ? value.replace(/[\u0000-\u001f\u007f]/g, ' ').slice(0, TEXT_CAP) : null
}

// A prompt stream that never yields: the CLI starts, no turn is ever sent.
function never() {
  return { [Symbol.asyncIterator]() { return { next: () => new Promise(() => {}) } } }
}

// Only what the model list needs from one `supportedModels()` row.
export function modelLine(row) {
  return { type: 'model', value: text(row?.value), resolved: text(row?.resolvedModel), name: text(row?.displayName) }
}

// The SDK options of a model list in `cwd` (see the header for why no settings source).
export function listOptions(cwd, env) {
  const options = { cwd, persistSession: false, settingSources: [] }
  if (env.PUPPETEER_CLAUDE_PATH) options.pathToClaudeCodeExecutable = env.PUPPETEER_CLAUDE_PATH
  return options
}

async function main() {
  const abortController = new AbortController()
  const options = { ...listOptions(process.argv[2] || process.cwd(), process.env), abortController }
  const timeout = setTimeout(() => {
    abortController.abort()
    finish([{ type: 'error', error: `no answer within ${TIMEOUT_MS} ms` }], 1)
  }, TIMEOUT_MS)
  try {
    const q = query({ prompt: never(), options })
    // Drain in the background so control responses flow.
    ;(async () => { try { for await (const m of q) void m /* nothing to read */ } catch { /* ended by the abort */ } })()
    const rows = await q.supportedModels()
    if (!Array.isArray(rows)) throw new Error('supportedModels() did not return a list')
    const lines = rows.map(modelLine).filter((l) => l.value)
    clearTimeout(timeout)
    abortController.abort()
    finish([...lines, { type: 'done', count: lines.length }], 0)
  } catch (err) {
    clearTimeout(timeout)
    abortController.abort()
    finish([{ type: 'error', error: text(String(err?.message ?? err).split('\n')[0]) || 'model list failed' }], 1)
  }
}

// Run as a script; imported by the test for `modelLine`.
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main()
