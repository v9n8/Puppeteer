#!/usr/bin/env node
// Claude context window probe: the window the CLI gives one account for each model,
// read with the SDK's `getContextUsage()`, the source a live run's context capture
// uses. No model call: the prompt stream never yields, nothing is persisted, no MCP
// server starts, no hook runs. A CLI-synced transcript does not record its window,
// so the app asks here instead of guessing from the model name.
//
// Run by the app with the account's env: CLAUDE_CONFIG_DIR of the account (none for
// the default profile), PUPPETEER_CLAUDE_PATH when set. The first stdin line is the
// request; one line per model follows, in request order, then exit 0 (also when a
// model fails). A malformed request is one request error line and exit 2.
//
//   in   {"type":"context_probe","models":["claude-opus-5-5"],"cwd":"/abs/dir"}
//   out  {"type":"_puppeteer_context_window","model":"claude-opus-5-5","reported":"claude-opus-5-5","maxTokens":400000}
//        {"type":"_puppeteer_context_window","model":"…","error":"…"}
//        {"type":"_puppeteer_context_window_error","error":"…"}
//
// Env (tests): PUPPETEER_CONTEXT_PROBE_MS (default 15000) the limit per model.

import { query } from '@anthropic-ai/claude-agent-sdk'
import { statSync } from 'node:fs'
import { isAbsolute } from 'node:path'
import { applySettingsDelivery } from './run-settings.mjs'

const TIMEOUT_MS = Number(process.env.PUPPETEER_CONTEXT_PROBE_MS ?? 15_000)
const MAX_MODELS = 8
const TEXT_CAP = 200

const emit = (line) => process.stdout.write(JSON.stringify(line) + '\n')

// Exit once every line is out: on macOS a pipe is written asynchronously, and a
// CLI child the SDK still holds after close() must not keep the probe alive.
const finish = (code) => process.stdout.write('', () => process.exit(code))

// Messages come from the CLI or the SDK: one line, capped.
function text(value) {
  return typeof value === 'string' ? value.split('\n')[0].replace(/[\u0000-\u001f\u007f]/g, ' ').slice(0, TEXT_CAP) : null
}

// The first stdin line, or null when stdin ends without one.
async function firstLine() {
  let buf = ''
  process.stdin.setEncoding('utf8')
  for await (const chunk of process.stdin) {
    buf += chunk
    const i = buf.indexOf('\n')
    if (i >= 0) return buf.slice(0, i)
  }
  return buf.trim() ? buf : null
}

// The models (deduplicated, in order) and cwd of a request, or the reason it is malformed.
function parseRequest(line) {
  if (line === null) return { error: 'no request line' }
  let req
  try {
    req = JSON.parse(line)
  } catch {
    return { error: 'request is not JSON' }
  }
  if (req?.type !== 'context_probe') return { error: 'request type is not context_probe' }
  const { models, cwd } = req
  if (!Array.isArray(models) || models.length === 0) return { error: 'models must be a non-empty list' }
  if (models.length > MAX_MODELS) return { error: `at most ${MAX_MODELS} models` }
  if (!models.every((m) => typeof m === 'string' && m.length > 0 && m.length <= TEXT_CAP)) {
    return { error: `every model must be a non-empty string of at most ${TEXT_CAP} characters` }
  }
  // null is "no cwd": a Rust caller may serialize an absent Option that way.
  if (cwd != null && (typeof cwd !== 'string' || !isAbsolute(cwd))) return { error: 'cwd must be an absolute path' }
  return { models: [...new Set(models)], cwd: cwd ?? undefined }
}

// One model's line. The prompt stream waits on `end` and yields nothing: the CLI
// starts and answers control requests, but no turn is ever sent.
async function probe(model, cwd) {
  let end
  const ended = new Promise((resolve) => { end = resolve })
  const prompt = (async function* idle() { await ended })()
  // Hooks off like a live run (run-settings.mjs): a cold CLI start fires SessionStart.
  // The settings files still load, for the account's auth and model settings.
  const settings = { disableAllHooks: true }
  const options = { model, persistSession: false, mcpServers: {}, strictMcpConfig: true, settings, stderr: () => { /* CLI chatter is not the answer */ } }
  if (cwd) options.cwd = cwd
  if (process.env.PUPPETEER_CLAUDE_PATH) options.pathToClaudeCodeExecutable = process.env.PUPPETEER_CLAUDE_PATH
  // Like a run's settings: over stdin if the CLI reads them there, else on argv.
  applySettingsDelivery(options, process.env)
  let q
  let timer
  try {
    // A missing cwd otherwise surfaces as the SDK's "native binary failed to launch",
    // which blames the CLI. A stat error (no access) becomes the line as it is.
    if (cwd && !statSync(cwd, { throwIfNoEntry: false })?.isDirectory()) throw new Error('cwd is not a directory')
    q = query({ prompt, options })
    const usage = await Promise.race([
      q.getContextUsage({ detail: 'summary' }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`no answer within ${TIMEOUT_MS} ms`)), TIMEOUT_MS)
      }),
    ])
    // `maxTokens` is the field the live capture records, not `rawMaxTokens`.
    const max = usage?.maxTokens
    if (!Number.isSafeInteger(max) || max <= 0) return { type: '_puppeteer_context_window', model, error: 'no positive maxTokens in the answer' }
    return { type: '_puppeteer_context_window', model, reported: text(usage.model), maxTokens: max }
  } catch (err) {
    return { type: '_puppeteer_context_window', model, error: text(String(err?.message ?? err)) || 'context probe failed' }
  } finally {
    clearTimeout(timer)
    end()
    try {
      q?.close()
    } catch (err) {
      // The line is already decided; a failing close only matters for the exit, which finish() forces.
      process.stderr.write(`context probe: close failed for ${model}: ${text(String(err?.message ?? err))}\n`)
    }
  }
}

async function main() {
  const req = parseRequest(await firstLine())
  if (req.error) {
    emit({ type: '_puppeteer_context_window_error', error: req.error })
    return finish(2)
  }
  // One at a time: each query starts its own CLI process.
  for (const model of req.models) emit(await probe(model, req.cwd))
  finish(0)
}

await main()
