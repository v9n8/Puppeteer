#!/usr/bin/env node
// Puppeteer — Claude sidecar.
//
// Hosts @anthropic-ai/claude-agent-sdk and bridges it to the Rust broker over
// newline-delimited JSON (NDJSON) on stdin/stdout. One sidecar process == one
// run (one persistent, multi-turn session).
//
// Protocol — IN (stdin, one JSON object per line):
//   { "type": "prompt", "text": "...", "options": { model?, effort?, cwd?, resume?,
//        permissionMode?, allowedTools?, includePartialMessages?, noTools? } }
//     noTools: true starts a session with NO tools and no settings (see applyNoTools).
//     First prompt starts the session; later prompts are follow-up user turns.
//   { "type": "permission_response", "requestId": "...", "decision": "allow"|"deny",
//        "reason"?: "...", "always"?: bool }
//   { "type": "interrupt" }   // ask the agent to stop at a safe boundary
//   { "type": "end_input" }   // no more user turns; let the session finish
//   { "type": "abort" }       // hard exit
//   { "type": "get_usage" }   // request a fresh /usage snapshot now (best-effort)
//
// Protocol — OUT (stdout, one JSON object per line):
//   <raw SDKMessage>           // emitted verbatim (type: system|assistant|user|
//                              // result|stream_event…) so the Rust drain's
//                              // existing stream-json parsing works unchanged.
//   { "type": "_puppeteer_ready", "capabilities": { "heartbeat_ms": 30000 } }
//   { "type": "_puppeteer_permission_request", requestId, tool_name, tool_input,
//        tool_use_id, title, description, display_name,
//        agent_id }             // the SDK's agentID inside a sub-agent, else null
//   { "type": "_puppeteer_stderr", "text": "..." }
//   { "type": "_puppeteer_usage", usage }  // structured /usage data (plan rate-limit
//        utilization + reset windows), captured at turn end and on get_usage
//   { "type": "_puppeteer_context_usage", model, totalTokens, maxTokens,
//        categories: { <category id>: tokens }, mcpToolCount, mcpTools (top 5),
//        memoryFiles: { count, tokens }, messageBreakdown? }
//        (the context window's makeup after each turn's `result`, AC-08)
//   { "type": "_puppeteer_done" }          // query iterator finished
//   { "type": "_puppeteer_closed", "code": 0|1 }  // session fully torn down (the
//                                      // process exits right after, with `code`)
//   { "type": "_puppeteer_error", "error": "..." }
//   { "type": "_puppeteer_heartbeat" }     // every 30s: proves this bridge is alive
//   { "type": "_puppeteer_permission_cancelled", requestId, level, text }
//                                      // a request settled here (CLI cancelled
//                                      // it, or no answer can arrive any more)
//   { "type": "_puppeteer_steered", text, images }  // a steer reached the SDK
//   { "type": "_puppeteer_limit_reached", kind: "turns", limit }
//                                      // PUPPETEER_MAX_TURNS ended the turn (AC-23),
//                                      // right before its `error_max_turns` result
//   { "type": "_puppeteer_routing_clamp", tool_use_id, from, to }  // see routing-hook.mjs
//   { "type": "_puppeteer_mcp_blocked", server, source, reason }  // see mcp-guard.mjs
//
// Control messages are namespaced with a `_puppeteer_` prefix so they never collide
// with real stream-json message types.
//
// Resume: if options.resume is absent but PUPPETEER_RESUME_SESSION is set in env,
// the first prompt resumes that session — from PUPPETEER_RESUME_AT (a transcript
// entry uuid) when set, after a Rewind; as a copy (a new session id) when
// PUPPETEER_FORK_SESSION=1, for a Fork.

import { query } from '@anthropic-ai/claude-agent-sdk'
import { randomUUID } from 'node:crypto'
import readline from 'node:readline'
import { readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { withRoutingCeiling } from './routing-hook.mjs'
import { largeMcpResultOptions, withLargeMcpResults } from './large-result-hook.mjs'
import { applyMcpLockdown } from './mcp-guard.mjs'
import { additionalDirectoriesFrom } from './run-dirs.mjs'
import { onElicitation } from './elicitation.mjs'

// --- Orphan guard ------------------------------------------------------------
// Puppeteer spawns this sidecar as the leader of its own process group and says so
// with PUPPETEER_OWN_PROCESS_GROUP=1 (removed here so no child inherits it). If
// Puppeteer dies without stopping us (crash, force quit), we are re-parented and
// nobody reads our output any more: tear the whole group down (CLI, MCP
// servers, tool processes) rather than letting a turn run on, burning tokens,
// with nobody listening. Processes that left the group are listed by Puppeteer's
// background-process view at its next launch. POSIX only: on Windows the flag is
// not set, and the Job Object Puppeteer puts us in kills the tree when it dies.
const OWN_GROUP = process.env.PUPPETEER_OWN_PROCESS_GROUP === '1'
delete process.env.PUPPETEER_OWN_PROCESS_GROUP
const PARENT_PID = process.ppid
let orphaned = false
function orphanTeardown() {
  if (orphaned) return
  orphaned = true
  // Survive our own group-wide SIGTERM long enough to follow up with SIGKILL.
  process.on('SIGTERM', () => {})
  try { process.kill(-process.pid, 'SIGTERM') } catch {}
  setTimeout(() => {
    try { process.kill(-process.pid, 'SIGKILL') } catch {}
    process.exit(1)
  }, 2000)
}
const parentGone = () => process.ppid !== PARENT_PID
if (OWN_GROUP && PARENT_PID > 1) {
  const watch = setInterval(() => {
    if (parentGone()) { clearInterval(watch); orphanTeardown() }
  }, Math.max(50, Number(process.env.PUPPETEER_PARENT_WATCH_MS) || 2000))
  watch.unref()
}
// A write to a closed stdout (EPIPE) is how the death of Puppeteer usually shows
// first; the re-parenting follows right after. Re-check then: orphaned → tear
// down, otherwise stop as before (the reader went away on purpose).
process.stdout.on('error', (err) => {
  if (err?.code !== 'EPIPE') throw err
  setTimeout(() => {
    if (OWN_GROUP && parentGone()) orphanTeardown()
    else process.exit(1)
  }, 300)
})

// Broker → sidecar inputs consumed by this process only. Captured once and
// removed from process.env so they never reach the Claude CLI child (or the MCP
// servers it spawns). PUPPETEER_MCP_SERVERS holds no secret (servers fetch theirs
// from the broker), but it is still this process's input only.
const SIDECAR_ENV = {}
for (const k of ['PUPPETEER_MCP_SERVERS', 'PUPPETEER_ALLOWED_TOOLS', 'PUPPETEER_APPEND_SYSTEM_PROMPT', 'PUPPETEER_SEED_STYLE', 'PUPPETEER_TURN_STATE']) {
  SIDECAR_ENV[k] = process.env[k]
  delete process.env[k]
}

function send(obj) {
  process.stdout.write(JSON.stringify(obj) + '\n')
}

// --- Global safety net -------------------------------------------------------
// Surface EVERY uncaught failure to the user as a friendly `_puppeteer_error` (which
// the broker forwards to the run log as an error line) instead of letting Node
// print a raw stack trace to stderr and exit — so the UI shows a clear message
// rather than the process appearing to "crash".
function reportFatal(err, context) {
  const msg = String(err && err.stack ? err.stack : err)
  try { send({ type: '_puppeteer_error', error: context ? `${context}: ${msg}` : msg }) } catch {}
}
process.on('uncaughtException', (err) => { reportFatal(err, 'Uncaught exception'); setTimeout(() => process.exit(1), 50) })
process.on('unhandledRejection', (err) => { reportFatal(err, 'Unhandled rejection'); setTimeout(() => process.exit(1), 50) })

// Liveness heartbeat. Driven by a plain timer — independent of the model or any
// tool — so the broker can tell a quiet-but-working session (heartbeats keep
// coming) from a dead or frozen bridge (they stop). unref: never keeps the
// process alive on its own.
// The interval is declared to the broker in `_puppeteer_ready.capabilities`;
// PUPPETEER_SIDECAR_HEARTBEAT_MS exists only so tests can run fast.
const HEARTBEAT_MS = Math.max(50, Number(process.env.PUPPETEER_SIDECAR_HEARTBEAT_MS) || 30_000)
setInterval(() => send({ type: '_puppeteer_heartbeat' }), HEARTBEAT_MS).unref()

// Pull the structured data behind the `/usage` command (session cost + claude.ai
// plan rate-limit utilization windows with real per-account reset times) off the
// live query and forward it. Best-effort: the method is experimental, only
// returns real windows for subscription (OAuth) sessions, and may be unavailable
// or slow at teardown — so it's fully guarded and never throws into the loop.
async function captureUsage() {
  if (usageCaptureInFlight) return
  const q = currentQuery
  const fn = q && q.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET
  if (typeof fn !== 'function') return
  usageCaptureInFlight = true
  let timer
  try {
    const usage = await Promise.race([
      fn.call(q),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('usage request timed out')), 8000)
      }),
    ])
    if (usage) send({ type: '_puppeteer_usage', usage })
  } catch (err) {
    send({ type: '_puppeteer_log', level: 'debug', text: `usage capture skipped: ${String(err)}` })
  } finally {
    if (timer) clearTimeout(timer)
    usageCaptureInFlight = false
  }
}

function requestUsageCapture() {
  const p = captureUsage()
  pendingUsageCaptures.add(p)
  p.finally(() => pendingUsageCaptures.delete(p))
}

// What the context window holds at the end of a turn (AC-08): tokens per
// category (system prompt, tool schemas, memory files, messages…), the
// heaviest MCP tools and the memory files — measured before anything is cut.
// `summary` answers from the last response's usage and local estimates;
// `full` would count every category with the token-count API. Same rules as
// captureUsage(): single-flight, 8s cap, never throws, never awaited in the
// message loop (its response rides that loop).
async function captureContext() {
  if (contextCaptureInFlight) return
  const q = currentQuery
  if (!q || typeof q.getContextUsage !== 'function') return
  contextCaptureInFlight = true
  let timer
  try {
    const usage = await Promise.race([
      q.getContextUsage({ detail: 'summary' }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('context usage request timed out')), 8000)
      }),
    ])
    if (usage) send({ type: '_puppeteer_context_usage', ...contextUsageSummary(usage) })
  } catch (err) {
    send({ type: '_puppeteer_log', level: 'debug', text: `context usage capture skipped: ${String(err)}` })
  } finally {
    if (timer) clearTimeout(timer)
    contextCaptureInFlight = false
  }
}

// The measurement without the per-square grid, per-skill and per-agent lists:
// one small line per turn in the run log.
function contextUsageSummary(u) {
  const list = (x) => (Array.isArray(x) ? x : [])
  const categories = {}
  for (const c of list(u.categories)) {
    // `id` is absent from a CLI that predates it; the name is the next best key.
    const key = c?.id || c?.name
    if (key && typeof c.tokens === 'number') categories[key] = (categories[key] || 0) + c.tokens
  }
  const mcpTools = list(u.mcpTools).filter((t) => typeof t?.tokens === 'number')
  const memoryFiles = list(u.memoryFiles)
  const summary = {
    model: u.model ?? null,
    totalTokens: u.totalTokens ?? null,
    maxTokens: u.maxTokens ?? null,
    categories,
    mcpToolCount: mcpTools.length,
    mcpTools: [...mcpTools]
      .sort((a, b) => b.tokens - a.tokens)
      .slice(0, 5)
      .map(({ name, serverName, tokens, isLoaded }) => ({ name, serverName, tokens, isLoaded })),
    memoryFiles: {
      count: memoryFiles.length,
      tokens: memoryFiles.reduce((sum, f) => sum + (Number(f?.tokens) || 0), 0),
    },
  }
  // How `messages` splits: tool calls and results vs. the conversation itself.
  const mb = u.messageBreakdown
  if (mb) {
    const { toolCallTokens, toolResultTokens, attachmentTokens, assistantMessageTokens, userMessageTokens } = mb
    summary.messageBreakdown = { toolCallTokens, toolResultTokens, attachmentTokens, assistantMessageTokens, userMessageTokens }
  }
  return summary
}

// In the usage captures' set, so the session's final flush waits for it too.
function requestContextCapture() {
  const p = captureContext()
  pendingUsageCaptures.add(p)
  p.finally(() => pendingUsageCaptures.delete(p))
}

async function flushUsageCaptures(timeoutMs = 3000) {
  if (!pendingUsageCaptures.size) return
  await Promise.race([
    Promise.allSettled([...pendingUsageCaptures]),
    new Promise((resolve) => setTimeout(resolve, timeoutMs)),
  ])
}

function startUsagePolling(intervalMs = 60_000) {
  if (usagePollTimer) return
  usagePollTimer = setInterval(() => requestUsageCapture(), intervalMs)
}

function stopUsagePolling() {
  if (!usagePollTimer) return
  clearInterval(usagePollTimer)
  usagePollTimer = null
}

// Async queue feeding the SDK's streaming-input prompt. Staying open across
// turns is what enables multi-turn + the canUseTool callback.
class MessageQueue {
  constructor() {
    this.items = []
    this.resolvers = []
    this.closed = false
  }
  push(item) {
    const r = this.resolvers.shift()
    if (r) r({ value: item, done: false })
    else this.items.push(item)
  }
  close() {
    this.closed = true
    let r
    while ((r = this.resolvers.shift())) r({ value: undefined, done: true })
  }
  [Symbol.asyncIterator]() {
    return {
      next: () => {
        if (this.items.length) return Promise.resolve({ value: this.items.shift(), done: false })
        if (this.closed) return Promise.resolve({ value: undefined, done: true })
        return new Promise((resolve) => this.resolvers.push(resolve))
      },
    }
  }
}

// `images` is an array of { media_type, data(base64) }. With images, content
// becomes a block array the Agent SDK understands; otherwise a plain string.
function userMessage(text, images) {
  let content = text
  if (Array.isArray(images) && images.length) {
    content = []
    if (text) content.push({ type: 'text', text })
    for (const img of images) {
      content.push({
        type: 'image',
        source: { type: 'base64', media_type: img.media_type, data: img.data },
      })
    }
  }
  return { type: 'user', message: { role: 'user', content }, parent_tool_use_id: null }
}

const pendingPermissions = new Map() // requestId -> resolve fn
// Set once the broker closed our stdin: no permission answer can ever arrive
// after that, so waiting on one would hang the turn forever.
let inputClosed = false
let inputQueue = null

const INPUT_CLOSED_REASON =
  'Puppeteer can no longer show permission prompts for this session (its input channel closed). ' +
  'Do not retry; finish the turn and tell the user to send a follow-up message to continue.'

// Settle a pending request here (not via the broker) and tell the broker to drop
// the prompt it is showing.
function cancelPermission(requestId, reason, level, text) {
  const resolve = pendingPermissions.get(requestId)
  if (!resolve) return
  pendingPermissions.delete(requestId)
  resolve({ decision: 'deny', reason })
  send({ type: '_puppeteer_permission_cancelled', requestId, level, text })
}
const NO_TOOLS_REASON = 'This session has no tool access.'
// Auto mode promises that Claude, not the user, decides each call. The SDK asks
// the host only when its classifier could not approve a call, so the call is
// declined with a reason Claude can act on instead of opening a prompt.
const AUTO_DECLINED_REASON =
  'Auto mode could not approve this call on its own, and the user is not asked in Auto mode. ' +
  'Try another way to reach the goal. If no other way works, tell the user what you need and that they can switch the session to Manual to approve it.'
// Tools whose prompt is the interaction itself (the user answers a question or
// approves a plan), so they reach the user in every mode.
const USER_INTERACTION_TOOLS = ['AskUserQuestion', 'ExitPlanMode']
// System prompt of a tool-less side task; each task's own instructions come in
// the user message.
const SIDE_TASK_SYSTEM_PROMPT = "You are a text-processing engine inside the Puppeteer app. Follow the user's instruction exactly and return only the requested output."

// Agents never read the OS secret store where Puppeteer keeps PATs / tokens (and the
// sealed secret notes vault): the macOS Keychain, the Linux Secret Service / KWallet,
// the Windows Credential Manager. Deny rules hold in every permission mode, bypass
// included. Every OS gets every rule: a rule for another OS never fires, and WSL can
// still reach the Windows store (`cmdkey.exe`, `powershell.exe`).
// This is a deny list, not a security boundary: a determined agent goes around it
// (another binary or path, a script, other casing — Bash rules are case-sensitive),
// which is why secret notes are also encrypted under a password only the user knows.
const SECRET_SERVICE_BUSES = ['org.freedesktop.secrets', 'org.kde.kwalletd']
const KEYCHAIN_DENY_RULES = [
  'Bash(security find-generic-password:*)',
  'Bash(security find-internet-password:*)',
  'Bash(security dump-keychain:*)',
  'Bash(security export:*)',
  // Linux: the store's own CLIs (they do nothing else), and D-Bus clients that
  // name the store's service.
  ...['secret-tool', 'kwallet-query', 'kwalletcli'].map((cli) => `Bash(${cli}:*)`),
  ...['gdbus', 'busctl', 'dbus-send', 'qdbus'].flatMap((cli) =>
    SECRET_SERVICE_BUSES.map((bus) => `Bash(${cli} *${bus}*)`)),
  // Windows, from Git Bash / WSL and from the PowerShell tool (whose rules match
  // case-insensitively, with or without `.exe`).
  ...['cmdkey', 'cmdkey.exe', 'vaultcmd', 'vaultcmd.exe'].map((cli) => `Bash(${cli}:*)`),
  ...['cmdkey', 'vaultcmd'].map((cli) => `PowerShell(${cli}:*)`),
  ...['Get-StoredCredential', 'CredRead', 'CredEnumerate', 'PasswordVault'].flatMap((api) =>
    [`Bash(*${api}*)`, `PowerShell(*${api}*)`]),
]

// Lock a session's options down to text-only: no built-in tools, no MCP servers
// (passed or from settings/plugins), no skills, and any tool call that still
// reaches the permission layer is denied — never auto-approved. Used for the
// translation engine, whose prompts carry UNTRUSTED text (Slack messages, GitHub
// comments) that could otherwise prompt-inject a Bash/Write/WebFetch call.
// It also loads no user/project settings, hooks or CLAUDE.md and runs on a short
// prompt of its own: none of that belongs in a one-off translation (AC-12).
// Overrides whatever the caller or env fallbacks set.
function applyNoTools(options) {
  options.settingSources = []
  options.systemPrompt = { type: 'custom', prompt: SIDE_TASK_SYSTEM_PROMPT }
  options.tools = []
  options.allowedTools = []
  options.mcpServers = {}
  options.strictMcpConfig = true
  options.skills = []
  // 'dontAsk' denies anything not pre-approved instead of prompting; the
  // callback is a second wall in case a call still asks.
  options.permissionMode = 'dontAsk'
  options.canUseTool = async () => ({ behavior: 'deny', message: NO_TOOLS_REASON })
  delete options.allowDangerouslySkipPermissions
  return options
}

// Verify before done (AC-24): a worker's or unattended turn (always), or a watched
// one that opted in (UX-105), should not end on "done" after changing files with
// no check run. The `Stop` hook sends the agent back
// once per turn with VERIFY_REASON when the turn changed files (an edit tool, or
// a Bash command that writes) and ran no check. Puppeteer's own internal hook,
// not a user-editable one. The tools come from the tool hooks, not from the
// message loop: the SDK runs a hook as soon as the CLI asks, possibly before the
// loop has read the messages that came before it.
const VERIFY_REASON = "Before finishing, run the project's tests or checks for the files you changed and report the result. If none apply, say why."
const EDIT_TOOLS = ['Edit', 'Write', 'MultiEdit', 'NotebookEdit']
// A heuristic, not a parser: a missed command costs one extra round, a false
// match one missed reminder.
const CHECK_COMMANDS = [
  /\b(pnpm|npm|yarn|bun)\s+(run\s+)?(test|lint|build|check|typecheck)\b/,
  /\bcargo\s+(test|check|build|clippy|nextest)\b/,
  /\bnode\s+(--test\b|\S*test\S*\.[cm]?js\b)/,
  /\b(pytest|vitest|jest|tsc|eslint|ruff|mypy)\b/,
  /\bpython3?\s+-m\s+(pytest|unittest)\b/,
  /\bgo\s+(test|vet|build)\b/,
  // As a command, not a word in a message (`git commit -m "make it work"`).
  /(^|[;&|(]\s*)(make|gradle|\.\/gradlew|mvn)\b/,
]
const WRITE_COMMANDS = [
  // A redirect to a file (not `2>&1`, `>/dev/null`, `=>` or `->`).
  /(?<![0-9&=-])>>?\s*(?!&|\/dev\/null)[^\s|&;]/,
  /\b(sed|perl)\s+(-\S+\s+)*-i/,
  /\b(tee|rm|mv|cp|touch|mkdir|truncate|patch)\b/,
  /\bgit\s+(apply|checkout|restore|rm|mv)\b/,
]
function verifyOnStopHooks() {
  const turn = { edited: false, checked: false, blocked: false }
  // A failed edit changed nothing; a failed check (red tests) still ran.
  const track = async (input) => {
    const ran = input.hook_event_name === 'PostToolUse'
    if (EDIT_TOOLS.includes(input.tool_name)) {
      if (ran) turn.edited = true
    } else if (input.tool_name === 'Bash') {
      const command = String(input.tool_input?.command ?? '')
      if (CHECK_COMMANDS.some((re) => re.test(command))) turn.checked = true
      if (ran && WRITE_COMMANDS.some((re) => re.test(command))) turn.edited = true
    }
    return {}
  }
  // Blocks once per turn: `stop_hook_active` is set on the stop that follows a
  // block, and `blocked` holds even if it were not.
  const stop = async (input) => {
    if (turn.edited && !turn.checked && !turn.blocked && !input.stop_hook_active) {
      turn.blocked = true
      return { decision: 'block', reason: VERIFY_REASON }
    }
    // The turn ends: the next one starts clean.
    turn.edited = turn.checked = turn.blocked = false
    return {}
  }
  // Every event key holds a matcher list: one undefined event drops every hook
  // (fixed in SDK 0.3.321).
  const tools = [{ matcher: [...EDIT_TOOLS, 'Bash'].join('|'), hooks: [track] }]
  return { PostToolUse: tools, PostToolUseFailure: tools, Stop: [{ hooks: [stop] }] }
}

// Claude Code reads AGENTS.md (Codex's file) when a project has no CLAUDE.md. Where every
// AGENTS.md from cwd up to the root holds nothing but Puppeteer-written blocks, those only duplicate
// the rules Claude already gets from .claude/rules — so turn the fallback off for that session.
// The switch drops ALL AGENTS.md files, so any hand-written content keeps it on (the Puppeteer app
// warns about the duplication instead).
const PUPPETEER_BLOCK = /<!-- puppeteer:([\w-]+):([\w-]+) START -->[\s\S]*?<!-- puppeteer:\1:\2 END -->/g
function puppeteerManagesAgentsMd(cwd) {
  let dir = resolve(cwd || process.cwd())
  let sawPuppeteerBlocks = false
  for (;;) {
    let text = null
    try {
      text = readFileSync(join(dir, 'AGENTS.md'), 'utf8')
    } catch { /* no AGENTS.md here */ }
    if (text !== null) {
      const rest = text.replace(PUPPETEER_BLOCK, '')
      if (rest.trim() !== '') return false
      if (rest !== text) sawPuppeteerBlocks = true
    }
    const parent = dirname(dir)
    if (parent === dir) return sawPuppeteerBlocks
    dir = parent
  }
}
function claudeMdOnly(options) {
  options.settings = {
    pluginConfigs: { 'agents-md@builtin': { options: { instructionFiles: 'claude-md' } } },
  }
}

// Reasoning effort (UX-16). The options are fixed before the CLI starts, so the
// SDK's per-model info (`supportedModels()`) is not there yet to check against.
// This table copies the CLI's own checks instead (claude-agent-sdk 0.3.319): the
// models below take no effort / no `xhigh` / no `max`; every other model —
// newer ids, family aliases, the engine default — takes all five, and the CLI
// still lowers a level its model cannot run. Same table as `claudeEffortLevels`
// in src/lib/engineOptions.ts.
const EFFORT_LEVELS = ['low', 'medium', 'high', 'xhigh', 'max']
const NO_EFFORT_MODELS = ['claude-opus-4-0', 'claude-opus-4-1', 'claude-sonnet-4-0', 'claude-sonnet-4-5', 'claude-haiku-4-5']
const NO_XHIGH_MODELS = ['claude-opus-4-5', 'claude-opus-4-6', 'claude-sonnet-4-6']
const NO_MAX_MODELS = ['claude-opus-4-5']
// `us.anthropic.claude-sonnet-4-5-20250929-v1:0`, `claude-opus-4-6[1m]`,
// `claude-sonnet-4-5@20250929` → the bare model name.
function canonicalClaudeModel(model) {
  let m = String(model || '').trim().toLowerCase()
  const at = m.indexOf('claude-')
  if (at > 0) m = m.slice(at)
  return m.replace(/\[.*\]$/, '').replace(/[@:].*$/, '').replace(/-v\d+$/, '').replace(/-\d{8}$/, '')
}
function claudeEffortLevels(model) {
  const m = canonicalClaudeModel(model)
  if (m.startsWith('claude-3-') || NO_EFFORT_MODELS.includes(m)) return []
  return EFFORT_LEVELS.filter((l) =>
    !(l === 'xhigh' && NO_XHIGH_MODELS.includes(m)) && !(l === 'max' && NO_MAX_MODELS.includes(m)))
}

let currentQuery = null
let started = false
let usageCaptureInFlight = false
let contextCaptureInFlight = false
let usagePollTimer = null
const pendingUsageCaptures = new Set()

function startQuery(firstText, opts = {}, firstImages) {
  inputQueue = new MessageQueue()
  // No block before a slash command: it would run as chat (FX-18).
  const cmd = firstText.startsWith('/')
  // UX-103: date + git state.
  const state = !cmd && !opts.noTools && SIDECAR_ENV.PUPPETEER_TURN_STATE
  // A resumed session keeps its first turn's system prompt: a style changed since
  // comes as a block (the broker's <session-framing>) before this message.
  const styleSeed = !cmd && SIDECAR_ENV.PUPPETEER_SEED_STYLE
  if (styleSeed) firstText = firstText ? `${styleSeed}\n\n${firstText}` : styleSeed
  if (state) firstText = firstText ? `${state}\n\n${firstText}` : state
  inputQueue.push(userMessage(firstText, firstImages))

  // Auto-allowed tools (e.g. a conductor's own `mcp__conductor`). Bare names are
  // matched here inside canUseTool rather than passed to the SDK as
  // allowedTools: bare allowedTools entries shadow the callback and make the SDK
  // warn (CLAUDE_SDK_CAN_USE_TOOL_SHADOWED). Scoped rules like `Bash(git:*)`
  // still go to the SDK as allowedTools.
  let allowedTools = null
  if (Array.isArray(opts.allowedTools)) allowedTools = opts.allowedTools
  else if (SIDECAR_ENV.PUPPETEER_ALLOWED_TOOLS) {
    // Resume fallback (like PUPPETEER_MCP_SERVERS): a conductor's own `mcp__conductor`
    // tools stay auto-allowed in gated permission modes.
    try {
      const parsed = JSON.parse(SIDECAR_ENV.PUPPETEER_ALLOWED_TOOLS)
      if (Array.isArray(parsed)) allowedTools = parsed
    } catch { /* ignore malformed env */ }
  }
  const autoAllowNames = (allowedTools || []).filter((t) => typeof t === 'string' && !t.includes('('))
  const scopedAllowRules = (allowedTools || []).filter((t) => typeof t === 'string' && t.includes('('))
  // `mcp__server` covers every tool of that server (`mcp__server__tool`).
  const isAutoAllowed = (toolName) =>
    autoAllowNames.some((n) => toolName === n || (n.startsWith('mcp__') && toolName.startsWith(n + '__')))

  const permissionMode = opts.permissionMode || process.env.PUPPETEER_PERMISSION_MODE || 'default'
  const canUseTool = async (toolName, input, options) => {
    if (isAutoAllowed(toolName)) return { behavior: 'allow', updatedInput: input }
    // A user's own ask rule (permissions.ask) still asks: a person chose to be asked.
    if (permissionMode === 'auto' && !USER_INTERACTION_TOOLS.includes(toolName) && !options?.matchedAskRule) {
      send({ type: '_puppeteer_log', level: 'info', text: `${toolName} was declined: Auto mode could not approve it on its own, and Auto mode does not ask.` })
      return { behavior: 'deny', message: AUTO_DECLINED_REASON }
    }
    if (inputClosed) {
      send({ type: '_puppeteer_log', level: 'warn', text: `⚠ ${toolName} was denied: the session can no longer receive permission answers.` })
      return { behavior: 'deny', message: INPUT_CLOSED_REASON }
    }
    const requestId = randomUUID()
    send({
      type: '_puppeteer_permission_request',
      requestId,
      tool_name: toolName,
      tool_input: input,
      tool_use_id: options?.toolUseID ?? null,
      title: options?.title ?? null,
      description: options?.description ?? null,
      display_name: options?.displayName ?? null,
      agent_id: options?.agentID ?? null,
    })
    const decision = await new Promise((resolve) => {
      pendingPermissions.set(requestId, resolve)
      // The CLI withdrew the request (turn interrupted, tool aborted): nobody
      // will act on an answer any more, so settle it and drop the prompt.
      const signal = options?.signal
      if (signal) {
        const onAbort = () => cancelPermission(requestId, 'Request cancelled', 'info', `Permission request for ${toolName} was withdrawn.`)
        if (signal.aborted) onAbort()
        else signal.addEventListener('abort', onAbort, { once: true })
      }
    })
    // canUseTool can only allow or deny; anything other than an explicit
    // "allow" (including the legacy "ask") is treated as deny.
    if (decision.decision === 'allow') {
      const result = { behavior: 'allow', updatedInput: input }
      // AskUserQuestion is answered through updatedInput: the user's selections
      // are folded into the tool input so the tool echoes them as its `answers`
      // output back to the model. (PermissionResult has no separate result channel.)
      if (decision.answers && typeof decision.answers === 'object') {
        result.updatedInput = { ...input, answers: decision.answers }
        if (typeof decision.response === 'string' && decision.response) {
          result.updatedInput.response = decision.response
        }
      }
      return result
    }
    return { behavior: 'deny', message: decision.reason || 'Denied by user' }
  }

  const options = {
    permissionMode,
    // Per-turn option wins; else the broker's env default (session runs stream
    // deltas, also on resume where the first prompt carries no options).
    includePartialMessages:
      opts.includePartialMessages ?? process.env.PUPPETEER_PARTIAL_MESSAGES === '1',
    stderr: (data) => send({ type: '_puppeteer_stderr', text: data }),
    // What a sub-agent is doing (UX-110).
    agentProgressSummaries: !opts.noTools,
  }
  // 'bypassPermissions' auto-approves every tool call before canUseTool is ever
  // consulted, so passing the callback there only triggers the SDK's
  // CLAUDE_SDK_CAN_USE_TOOL_SHADOWED warning without ever running. Only wire the
  // permission modal when the mode can actually gate a call.
  if (permissionMode !== 'bypassPermissions') options.canUseTool = canUseTool
  options.disallowedTools = KEYCHAIN_DENY_RULES
  // Model: explicit per-turn option wins, else the broker-provided env default.
  if (opts.model) options.model = opts.model
  else if (process.env.PUPPETEER_MODEL) options.model = process.env.PUPPETEER_MODEL
  // Effort: same fallback as the model (a resumed first prompt has no options).
  // A level the model cannot take is left out: the model's default applies.
  const effort = opts.effort || process.env.PUPPETEER_EFFORT
  if (effort && claudeEffortLevels(options.model).includes(effort)) options.effort = effort
  // Fallback model (AC-17), from the broker's env on start and resume alike: the
  // CLI switches to it while the model is overloaded or unavailable and tries
  // the model again on the next user turn. The SDK throws on a fallback equal to
  // the model; a side task (noTools) already runs on a small model.
  const fallbackModel = process.env.PUPPETEER_FALLBACK_MODEL
  if (fallbackModel && fallbackModel !== options.model && opts.noTools !== true) options.fallbackModel = fallbackModel
  // Model-call limit of an unattended turn (AC-23: a schedule's or a Remote
  // Control start), from the broker's env. Over it the SDK ends the turn with
  // an `error_max_turns` result.
  const maxTurns = Number.parseInt(process.env.PUPPETEER_MAX_TURNS, 10)
  if (maxTurns > 0 && opts.noTools !== true) options.maxTurns = maxTurns
  // Verify before done (AC-24): set by the broker (UX-105).
  if (process.env.PUPPETEER_VERIFY_ON_STOP === '1' && opts.noTools !== true) options.hooks = verifyOnStopHooks()
  // A read chat: the next-prompt chip (UX-104).
  if (process.env.PUPPETEER_UNWATCHED !== '1' && opts.noTools !== true) options.promptSuggestions = true
  // Sub-agent ceiling (QO-06): no `Agent` call above the session's model family.
  if (process.env.PUPPETEER_ROUTING_CEILING === '1' && opts.noTools !== true) options.hooks = withRoutingCeiling(options.hooks, options.model, send)
  // Large MCP results (CA-37): preview + file, off unless the broker sets the limit.
  const largeMcp = opts.noTools !== true && largeMcpResultOptions(process.env)
  if (largeMcp) options.hooks = withLargeMcpResults(options.hooks, largeMcp)
  const extraDirs = opts.noTools !== true ? additionalDirectoriesFrom(process.env) : []
  if (extraDirs.length) options.additionalDirectories = extraDirs
  if (opts.cwd) options.cwd = opts.cwd
  // A throwaway session (translate) is never resumed: no transcript on disk.
  if (process.env.PUPPETEER_NO_PERSIST === '1') options.persistSession = false
  if (puppeteerManagesAgentsMd(opts.cwd)) claudeMdOnly(options)
  // Centrally-managed MCP servers injected per run (Record<name, config>).
  // MCP tools still flow through canUseTool → the permission modal is unchanged.
  // Per-turn option wins; else fall back to PUPPETEER_MCP_SERVERS (set by the broker
  // on RESUME, whose first prompt arrives via send_user_message without options —
  // without this fallback a resumed session loses all its MCP servers).
  if (opts.mcpServers && typeof opts.mcpServers === 'object') {
    options.mcpServers = opts.mcpServers
  } else if (SIDECAR_ENV.PUPPETEER_MCP_SERVERS) {
    try {
      const parsed = JSON.parse(SIDECAR_ENV.PUPPETEER_MCP_SERVERS)
      if (parsed && typeof parsed === 'object') options.mcpServers = parsed
    } catch { /* ignore malformed env; run without MCP rather than crash */ }
  }
  // Only the servers above load or answer (a side task has its own lockdown).
  const mcpGuard = opts.noTools === true ? null : applyMcpLockdown(options, send)
  const resume = opts.resume || process.env.PUPPETEER_RESUME_SESSION
  if (resume) options.resume = resume
  // Rewind: go on from this earlier entry of the session; what came after it
  // leaves the conversation (later resumes follow the new branch).
  if (resume && !opts.resume && process.env.PUPPETEER_RESUME_AT) options.resumeSessionAt = process.env.PUPPETEER_RESUME_AT
  // Fork (UX-28): the resumed session is copied to a new session id, which this
  // run goes on in; the source session is left as it is.
  if (resume && !opts.resume && process.env.PUPPETEER_FORK_SESSION === '1') options.forkSession = true
  // Bare names are handled by canUseTool (see isAutoAllowed); only scoped rules
  // reach the SDK. An explicit empty list is kept as-is.
  if (allowedTools && (scopedAllowRules.length || !allowedTools.length)) {
    options.allowedTools = scopedAllowRules
  }
  // Pin to a specific claude binary when the broker provides one; otherwise the
  // SDK uses its bundled CLI (both read the same macOS Keychain login).
  if (process.env.PUPPETEER_CLAUDE_PATH) options.pathToClaudeCodeExecutable = process.env.PUPPETEER_CLAUDE_PATH
  // GĐ6 (AC1): per-project git account context. Keep the default Claude Code
  // preset system prompt and APPEND our context (a plain string would replace
  // the whole prompt and lose tool guidance).
  // Resume fallback: a resumed first prompt carries no options, so the broker
  // passes the append via PUPPETEER_APPEND_SYSTEM_PROMPT: the one the session's
  // first turn had, byte for byte (AC-06).
  // `snapshot`: the SDK records the first turn's prompt and sends that on every
  // later turn and resume (a no-op where the account does not have it yet).
  // A tool-less side task (noTools) gets its own short prompt (applyNoTools).
  const appendSystemPrompt = opts.appendSystemPrompt || SIDECAR_ENV.PUPPETEER_APPEND_SYSTEM_PROMPT
  options.systemPrompt = { type: 'preset', preset: 'claude_code', snapshot: true }
  if (appendSystemPrompt) options.systemPrompt.append = String(appendSystemPrompt)
  if (opts.noTools === true) applyNoTools(options)
  else options.onElicitation = onElicitation(permissionMode, pendingPermissions, send)
  // 'warning' mode additionally polls /usage on an interval WHILE a run streams
  // (used when already near the plan limit). In every mode we still capture once
  // at `init` and once at `result` — piggybacking on this run's already-open
  // control channel is a near-free way to keep the plan % fresh (no extra
  // process, no completion tokens), so normal runs update the badge too.
  const usageCaptureMode = opts.usageCaptureMode || process.env.PUPPETEER_USAGE_CAPTURE_MODE || 'normal'
  const pollWhileRunning = usageCaptureMode === 'warning'
  const configuredUsagePollMs = Number(opts.usagePollMs || process.env.PUPPETEER_USAGE_POLL_MS || 60_000)
  const usagePollMs = Number.isFinite(configuredUsagePollMs) && configuredUsagePollMs >= 30_000
    ? configuredUsagePollMs
    : 60_000

  ;(async () => {
    let failed = false
    try {
      currentQuery = query({ prompt: inputQueue, options })
      if (pollWhileRunning) startUsagePolling(usagePollMs)
      for await (const message of currentQuery) {
        // The broker names the limit in the run's log and does not resume it.
        if (message && message.type === 'result' && message.subtype === 'error_max_turns' && options.maxTurns) {
          send({ type: '_puppeteer_limit_reached', kind: 'turns', limit: options.maxTurns })
        }
        // Emit raw stream-json so the Rust drain parses it like the CLI output.
        process.stdout.write(JSON.stringify(message) + '\n')
        mcpGuard?.(message)
        // Snapshot plan usage once the session is live (at init the CLI is up
        // and the control channel works; by `result` it's already tearing down).
        // Fire-and-forget — NEVER await here: the control response is multiplexed
        // onto THIS message stream, so awaiting blocks its own delivery and
        // deadlocks until the query closes. The loop must keep pulling, which is
        // exactly what drives the response back to captureUsage().
        if (message && message.type === 'system' && message.subtype === 'init') requestUsageCapture()
        // Refresh once more at turn end so the app-wide usage warning reflects
        // the tokens just consumed. Best-effort: may miss if the session tears
        // down first; captureUsage()'s single-flight dedupes with the init call.
        if (message && message.type === 'result') {
          requestUsageCapture()
          requestContextCapture()
        }
      }
      stopUsagePolling()
      await flushUsageCaptures()
      send({ type: '_puppeteer_done' })
    } catch (err) {
      failed = true
      send({ type: '_puppeteer_error', error: String(err && err.stack ? err.stack : err) })
    } finally {
      stopUsagePolling()
      await flushUsageCaptures()
      // `code` mirrors the process exit code: non-zero = the session failed.
      send({ type: '_puppeteer_closed', code: failed ? 1 : 0 })
      exitAfterSession(failed ? 1 : 0)
    }
  })()
}

// The session is over (finished, or the CLI died): nothing more can happen in
// this process, and a follow-up prompt pushed into the dead queue would vanish
// silently. Stop reading stdin so Node exits once stdout drains; the broker sees
// EOF and finishes the run (a follow-up then resumes in a fresh sidecar). The
// unref'd timer only fires if some stray handle still holds the loop open.
function exitAfterSession(code = 0) {
  process.exitCode = code
  rl.close()
  process.stdin.destroy()
  setTimeout(() => process.exit(code), 2000).unref()
}

function startUsageProbe(opts = {}) {
  inputQueue = new MessageQueue()
  inputQueue.push(userMessage('/usage'))

  const options = {
    permissionMode: opts.permissionMode || process.env.PUPPETEER_PERMISSION_MODE || 'default',
    includePartialMessages: false,
    // `/usage` needs no MCP; unmanaged servers must not even start.
    mcpServers: {}, strictMcpConfig: true,
    stderr: (data) => send({ type: '_puppeteer_stderr', text: data }),
  }
  if (opts.cwd) options.cwd = opts.cwd
  if (process.env.PUPPETEER_CLAUDE_PATH) options.pathToClaudeCodeExecutable = process.env.PUPPETEER_CLAUDE_PATH

  ;(async () => {
    try {
      currentQuery = query({ prompt: inputQueue, options })
      let closeScheduled = false
      let usageRequested = false
      const closeAfterUsageCapture = () => {
        if (closeScheduled) return
        closeScheduled = true
        ;(async () => {
          await flushUsageCaptures(10_000)
          if (inputQueue) inputQueue.close()
        })()
      }
      const requestUsageOnce = () => {
        if (usageRequested) return
        usageRequested = true
        requestUsageCapture()
        closeAfterUsageCapture()
      }
      for await (const message of currentQuery) {
        process.stdout.write(JSON.stringify(message) + '\n')
        if (message && message.type === 'system' && message.subtype === 'init') {
          requestUsageOnce()
        }
        if (message && message.type === 'result') {
          requestUsageOnce()
        }
      }
      await flushUsageCaptures()
      send({ type: '_puppeteer_done' })
    } catch (err) {
      send({ type: '_puppeteer_error', error: String(err && err.stack ? err.stack : err) })
    } finally {
      await flushUsageCaptures()
      send({ type: '_puppeteer_closed' })
    }
  })()
}

// Validate one model id by running the shortest possible real turn through the
// SAME SDK path a run uses — so the binary the SDK resolves (its bundled CLI, or
// PUPPETEER_CLAUDE_PATH when set) is exactly the one a real run would use. A direct
// `claude --model` spawn could hit a different binary and give a false verdict.
// Emits `_puppeteer_valid` on a successful result, `_puppeteer_invalid` (with a reason)
// when the turn errors or the model is rejected.
function startValidateModel(opts = {}) {
  inputQueue = new MessageQueue()
  inputQueue.push(userMessage('say ok'))

  // The bundled CLI does NOT hard-fail an unknown model — it warns on stderr and
  // silently falls back to a default, then completes a "successful" turn. So a
  // green result is not enough: an unrecognized id must be caught from this
  // warning, or we would green-light a model the run would never actually use.
  let stderrAll = ''
  // The SDK/stream path flags an unknown id with a structured stderr tag —
  // `[claude-code:unrecognized_model] {"model":"…","query_source":"sdk"}` — while
  // the print CLI uses a prose sentence. Match either so a fallback is caught.
  const UNKNOWN_MODEL_HINTS = ['unrecognized_model', 'is not a model this version of claude code recognizes']
  const options = {
    includePartialMessages: false,
    stderr: (data) => {
      const text = String(data || '')
      if (text.trim()) stderrAll += text
    },
  }
  if (opts.model) options.model = opts.model
  if (opts.cwd) options.cwd = opts.cwd
  if (process.env.PUPPETEER_NO_PERSIST === '1') options.persistSession = false
  if (process.env.PUPPETEER_CLAUDE_PATH) options.pathToClaudeCodeExecutable = process.env.PUPPETEER_CLAUDE_PATH
  // `say ok` needs no tools, settings, CLAUDE.md or MCP: loading them only costs
  // a large cache write per check. No tools also means nothing ever asks for a
  // permission, so the deny-all of applyNoTools never blocks the check.
  applyNoTools(options)

  const firstStderrLine = () => stderrAll.split('\n').map((l) => l.trim()).find(Boolean) || ''

  ;(async () => {
    try {
      currentQuery = query({ prompt: inputQueue, options })
      let completed = false
      let failure = ''
      for await (const message of currentQuery) {
        if (message && message.type === 'result') {
          if (message.subtype === 'success') completed = true
          else failure = message.subtype || 'result_error'
          break
        }
      }
      if (inputQueue) inputQueue.close()
      // A turn can complete on a fallback even though the id was never honored.
      const lowered = stderrAll.toLowerCase()
      const unrecognized = UNKNOWN_MODEL_HINTS.some((h) => lowered.includes(h))
      if (completed && !unrecognized) {
        send({ type: '_puppeteer_valid' })
      } else if (unrecognized) {
        send({ type: '_puppeteer_invalid', error: 'Not recognized by this Claude Code version' })
      } else {
        send({ type: '_puppeteer_invalid', error: failure || firstStderrLine() || 'No successful result' })
      }
    } catch (err) {
      // A model the CLI rejects outright throws here; the reason is usually in
      // the error message (and sometimes only on stderr), so prefer either.
      const msg = String(err && err.message ? err.message : err).trim()
      send({ type: '_puppeteer_invalid', error: msg || firstStderrLine() || 'Validation failed' })
    } finally {
      if (inputQueue) inputQueue.close()
      send({ type: '_puppeteer_closed' })
    }
  })()
}

const rl = readline.createInterface({ input: process.stdin })
rl.on('line', (raw) => {
  const line = raw.trim()
  if (!line) return
  let cmd
  try {
    cmd = JSON.parse(line)
  } catch {
    return
  }
  switch (cmd.type) {
    case 'prompt':
      if (!started) {
        started = true
        startQuery(cmd.text ?? '', cmd.options || {}, cmd.images)
      } else if (inputQueue) {
        // A follow-up is a turn of its own: priority `later` has the CLI run it
        // after any turn in flight, never fold it in (the broker logged it as a
        // new Rewind turn). The broker already holds follow-ups until a turn
        // ends; this covers one landing as the engine starts a turn itself.
        inputQueue.push({ ...userMessage(cmd.text ?? '', cmd.images), priority: 'later' })
      }
      break
    // Steer: a message for the turn in flight. Priority `next` has the CLI fold
    // it into the running turn between tool calls instead of queueing a new
    // turn; a turn that has just ended takes it as the next prompt. Reported
    // back once handed over: the broker logs a steer only when one landed.
    case 'steer':
      if (started && inputQueue) {
        inputQueue.push({ ...userMessage(cmd.text ?? '', cmd.images), priority: 'next' })
        send({ type: '_puppeteer_steered', text: cmd.text ?? '', images: cmd.images })
      } else {
        send({ type: '_puppeteer_log', level: 'warn', text: '⚠ Steer not applied: no turn is running.' })
      }
      break
    case 'permission_response': {
      const resolve = pendingPermissions.get(cmd.requestId)
      if (resolve) {
        pendingPermissions.delete(cmd.requestId)
        resolve(cmd)
      }
      break
    }
    case 'interrupt':
      if (currentQuery && typeof currentQuery.interrupt === 'function') {
        currentQuery.interrupt().catch((e) => send({ type: '_puppeteer_stderr', text: String(e) }))
      }
      break
    // Stop one background task the session keeps alive (a backgrounded Bash,
    // a background subagent). The CLI then drops it from the live set.
    case 'stop_task':
      if (currentQuery && typeof currentQuery.stopTask === 'function') {
        currentQuery.stopTask(cmd.taskId).catch((e) => send({ type: '_puppeteer_stderr', text: `stop_task ${cmd.taskId}: ${e}` }))
      } else {
        send({ type: '_puppeteer_stderr', text: `stop_task ${cmd.taskId}: no session is running` })
      }
      break
    case 'end_input':
      if (inputQueue) inputQueue.close()
      break
    case 'get_usage':
      captureUsage()
      break
    case 'usage_probe':
      if (!started) {
        started = true
        startUsageProbe(cmd.options || {})
      } else {
        requestUsageCapture()
      }
      break
    case 'validate_model':
      if (!started) {
        started = true
        startValidateModel(cmd.options || {})
      }
      break
    case 'abort':
      process.exit(0)
      break
    default:
      break
  }
})

rl.on('close', () => {
  // stdin closed by the broker → end the session input. The SDK keeps the CLI
  // running until its turn ends, so a tool may still ask for permission — but no
  // answer can reach us any more: settle every open request now (and deny new
  // ones in canUseTool) instead of leaving the turn blocked forever.
  inputClosed = true
  if (inputQueue) inputQueue.close()
  for (const requestId of [...pendingPermissions.keys()]) {
    cancelPermission(requestId, INPUT_CLOSED_REASON, 'warn', '⚠ An open permission request was denied: the session can no longer receive answers.')
  }
})

send({ type: '_puppeteer_ready', capabilities: { heartbeat_ms: HEARTBEAT_MS } })
