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
//   { "type": "_puppeteer_steered", id?, text, images }  // a steer reached the SDK
//   { "type": "_puppeteer_steer_refused", id? }  // or did not (no turn)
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
import { withRoutingCeiling } from './routing-hook.mjs'
import { applyMcpLockdown } from './mcp-guard.mjs'
import { applyServerProtection, PROTECTED_ENV } from './server-protection.mjs'
import { createTaskOutputTail } from './task-output-tail.mjs'
import { additionalDirectoriesFrom } from './run-dirs.mjs'
import { onElicitation } from './elicitation.mjs'
import { applyThinking } from './thinking-options.mjs'
import { exitDrained } from './fatal-exit.mjs'
import { errorText } from './error-text.mjs'
import { applyRunSettings, applySettingsDelivery } from './run-settings.mjs'
import { canonicalClaudeModel, claudeEffortLevels } from './effort-levels.mjs'
import { liveMode, liveModel, noteSession, reconfigure, switchEcho } from './reconfigure.mjs'
import { MessageQueue, userMessage } from './message-queue.mjs'
import { applyNoTools, claudeMdOnly, disallowedToolsFor, puppeteerManagesAgentsMd, verifyOnStopHooks } from './run-options.mjs'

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
for (const k of ['PUPPETEER_MCP_SERVERS', 'PUPPETEER_ALLOWED_TOOLS', 'PUPPETEER_APPEND_SYSTEM_PROMPT', 'PUPPETEER_SEED_STYLE', 'PUPPETEER_TURN_STATE', PROTECTED_ENV]) {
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
process.on('uncaughtException', (err) => { reportFatal(err, 'Uncaught exception'); exitDrained(1) })
process.on('unhandledRejection', (err) => { reportFatal(err, 'Unhandled rejection'); exitDrained(1) })

// Liveness heartbeat. Driven by a plain timer — independent of the model or any
// tool — so the broker can tell a quiet-but-working session (heartbeats keep
// coming) from a dead or frozen bridge (they stop). unref: never keeps the
// process alive on its own.
// The interval is declared to the broker in `_puppeteer_ready.capabilities`;
// PUPPETEER_SIDECAR_HEARTBEAT_MS exists only so tests can run fast.
const HEARTBEAT_MS = Math.max(50, Number(process.env.PUPPETEER_SIDECAR_HEARTBEAT_MS) || 30_000)
setInterval(() => send({ type: '_puppeteer_heartbeat' }), HEARTBEAT_MS).unref()
// PUPPETEER_SIDECAR_CAPTURE_MS (tests only) shortens the 8 s capture cap.
const CAPTURE_MS = Math.max(50, Number(process.env.PUPPETEER_SIDECAR_CAPTURE_MS) || 8000)

// `release` runs when the CLI settles the request (the SDK rejects pending ones
// on close), not at our timeout, so none stack up; a late rejection is handled.
function heldRequest(start, release) {
  const request = new Promise((resolve) => resolve(start()))
  request.then(release, release)
  return request
}

// Forward the data behind `/usage` (cost + plan rate-limit windows and resets;
// real windows only for OAuth sessions). Best-effort: the method is experimental
// and may be missing or slow at teardown, so it never throws into the loop.
async function captureUsage() {
  if (usageCaptureInFlight) return
  const q = currentQuery
  const fn = q && q.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET
  if (typeof fn !== 'function') return
  usageCaptureInFlight = true
  let timer
  try {
    const usage = await Promise.race([
      // skipBehaviors: no scan of a week of transcripts for `behaviors` (unused).
      heldRequest(() => fn.call(q, { skipBehaviors: true }), () => { usageCaptureInFlight = false }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('usage request timed out')), CAPTURE_MS)
      }),
    ])
    if (usage) send({ type: '_puppeteer_usage', usage })
  } catch (err) {
    send({ type: '_puppeteer_log', level: 'debug', text: `usage capture skipped: ${String(err)}` })
  } finally {
    if (timer) clearTimeout(timer)
  }
}

function requestUsageCapture() {
  const p = captureUsage()
  pendingUsageCaptures.add(p)
  p.finally(() => pendingUsageCaptures.delete(p))
}

// What the context window holds at turn end (AC-08): tokens per category, the
// heaviest MCP tools and the memory files. `summary` uses the last response's
// usage and local estimates. Same rules as captureUsage(); never awaited in the
// message loop (its answer rides that loop).
async function captureContext() {
  if (contextCaptureInFlight) return
  const q = currentQuery
  if (!q || typeof q.getContextUsage !== 'function') return
  contextCaptureInFlight = true
  let timer
  try {
    const usage = await Promise.race([
      heldRequest(() => q.getContextUsage({ detail: 'summary' }), () => { contextCaptureInFlight = false }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('context usage request timed out')), CAPTURE_MS)
      }),
    ])
    if (usage) send({ type: '_puppeteer_context_usage', ...contextUsageSummary(usage) })
  } catch (err) {
    send({ type: '_puppeteer_log', level: 'debug', text: `context usage capture skipped: ${String(err)}` })
  } finally {
    if (timer) clearTimeout(timer)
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
// Auto mode promises that Claude, not the user, decides each call. The SDK asks
// the host only when its classifier could not approve a call, so the call is
// declined with a reason Claude can act on instead of opening a prompt.
const AUTO_DECLINED_REASON =
  'Auto mode could not approve this call on its own, and the user is not asked in Auto mode. ' +
  'Try another way to reach the goal. If no other way works, tell the user what you need and that they can switch the session to Manual to approve it.'
// Tools whose prompt is the interaction itself (the user answers a question or
// approves a plan), so they reach the user in every mode.
const USER_INTERACTION_TOOLS = ['AskUserQuestion', 'ExitPlanMode']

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
  // A resumed session keeps its first turn's system prompt: a style or app
  // language changed since comes as a block (the broker's <session-framing>)
  // before this message.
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
    if (liveMode() === 'auto' && !USER_INTERACTION_TOOLS.includes(toolName) && !options?.matchedAskRule) {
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
  options.disallowedTools = disallowedToolsFor(process.env)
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
  // A read chat: the next-prompt chip (UX-104), unless turned off (AF-06).
  if (process.env.PUPPETEER_UNWATCHED !== '1' && process.env.PUPPETEER_PROMPT_SUGGESTIONS_OFF !== '1' && opts.noTools !== true) options.promptSuggestions = true
  // Sub-agent ceiling (QO-06): no `Agent` call above the session's model family.
  if (process.env.PUPPETEER_ROUTING_CEILING === '1' && opts.noTools !== true) options.hooks = withRoutingCeiling(options.hooks, liveModel, send)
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
  const mcpGuard = opts.noTools === true ? null : applyMcpLockdown(options, send, () => currentQuery)
  // Production servers ask through the app dialog in every mode, Bypass included.
  if (opts.noTools !== true) applyServerProtection(options, { raw: SIDECAR_ENV[PROTECTED_ENV], mode: liveMode, pending: pendingPermissions, send })
  const taskTail = opts.noTools === true ? null : createTaskOutputTail({ send, cwd: options.cwd || process.cwd() })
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
  // Per-project git account context. Keep the default Claude Code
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
  else options.onElicitation = onElicitation(liveMode, pendingPermissions, send)
  applyThinking(options, opts, canonicalClaudeModel)
  applyRunSettings(options, opts, send)
  applySettingsDelivery(options, process.env)
  noteSession(options, effort)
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
        if (switchEcho(message)) continue
        // Emit raw stream-json so the Rust drain parses it like the CLI output.
        process.stdout.write(JSON.stringify(message) + '\n')
        mcpGuard?.(message)
        taskTail?.observe(message)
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
      send({ type: '_puppeteer_error', error: errorText(err) })
    } finally {
      stopUsagePolling()
      await flushUsageCaptures()
      taskTail?.close()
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
// unref'd timer only fires if a stray handle or unread output holds the loop.
function exitAfterSession(code = 0) {
  process.exitCode = code
  rl.close()
  process.stdin.destroy()
  setTimeout(exitDrained, 2000, code).unref()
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
  // Same pinned env as a run: a settings file must not move the probe's API host.
  applyRunSettings(options, opts, send)
  applySettingsDelivery(options, process.env)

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
    // back by id either way: the broker logs a steer only when one landed.
    case 'steer':
      if (started && inputQueue) {
        inputQueue.push({ ...userMessage(cmd.text ?? '', cmd.images), priority: 'next' })
        send({ type: '_puppeteer_steered', id: cmd.id, text: cmd.text ?? '', images: cmd.images })
      } else {
        send({ type: '_puppeteer_log', level: 'warn', text: '⚠ Steer not applied: no turn is running.' })
        send({ type: '_puppeteer_steer_refused', id: cmd.id })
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
    // Model / effort / mode of the live session, before its next message (TR-14).
    case 'reconfigure':
      reconfigure(cmd, currentQuery, send)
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
    case 'abort':
      exitDrained(0)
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
