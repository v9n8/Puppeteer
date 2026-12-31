// "Production — always ask": a command an agent runs on a server the user marked
// protected waits for the user's approval in the app's dialog, once only, in
// every permission mode, Bypass included. The broker gives the run's protected
// servers in PUPPETEER_PROTECTED_SERVERS (id, label, ssh alias, host; nothing
// secret; `unavailable` when it could not read them).
//
// A PreToolUse hook does it, because hooks run in every mode while canUseTool is
// not even wired in Bypass (main.mjs), and a standing allow (a bare
// auto-allowed name, a scoped allow rule) answers canUseTool without asking. The
// hook itself asks through the sidecar's permission channel (the requestId map
// that stdin `permission_response` settles, as canUseTool and onElicitation do)
// and returns allow / deny. It never returns `ask` (no callback takes it in
// Bypass) nor `{}` for a protected target (canUseTool could then allow it on a
// standing rule). Its matcher blocks on a failure or timeout (`onFailure`).
//
// Targets: `vps_run` of the built-in `puppeteer` server on a protected id, and a
// shell line (Bash, PowerShell, Monitor, a skill's `!command`) that has an ssh
// tool word and names a protected alias or host as a word of its own. Matching
// words is a speed bump, not a boundary: `ssh $HOST`, a script, another address
// of the same machine are not caught.

import { randomUUID } from 'node:crypto'

export const PROTECTED_ENV = 'PUPPETEER_PROTECTED_SERVERS'
export const VPS_RUN_TOOL = 'mcp__puppeteer__vps_run'
// Tools whose input carries a shell line in `command`.
export const SHELL_TOOLS = ['Bash', 'PowerShell', 'Monitor']
// A person may answer late; the CLI's default hook timeout would end the wait.
export const PROTECTION_TIMEOUT_S = 24 * 60 * 60
const TOOL_WORDS = new Set(['ssh', 'scp', 'sftp', 'rsync', 'mosh', 'autossh', 'sshpass', 'ssh-copy-id'])
// The list could not be read: any target counts, and no server can be named.
export const UNKNOWN = Object.freeze({ id: null, label: null })

export const protectionDeniedReason = (label) =>
  `Server ${label ?? 'this server'} has Production protection on, so every command on it needs the user's approval. ` +
  'Switch the session to Manual to run commands on this server.'

const INPUT_CLOSED_REASON =
  'Puppeteer can no longer show permission prompts for this session (its input channel closed). ' +
  'Do not retry; finish the turn and tell the user to send a follow-up message to continue.'

const isText = (v) => typeof v === 'string' && v !== ''
const lower = (v) => (typeof v === 'string' ? v.toLowerCase() : null)

// null: no list given (not a run the broker started), so nothing is protected.
// `{ unknown: true }`: given but unreadable, so every target counts (fail closed).
export function parseProtectedList(raw) {
  if (raw === undefined) return null
  let parsed
  try {
    parsed = JSON.parse(raw)
  } catch {
    return { unknown: true } // `unavailable` or a broken value
  }
  if (!Array.isArray(parsed)) return { unknown: true }
  const valid = (s) => s && typeof s === 'object' && isText(s.id) && isText(s.label) && isText(s.host) && (s.alias == null || isText(s.alias))
  if (!parsed.every(valid)) return { unknown: true }
  return { servers: parsed.map(({ id, label, alias, host }) => ({ id, label, alias: alias ?? null, host })) }
}

// Words of a shell line: split on whitespace and shell punctuation, never on
// `.` `/` `-` `_` (hosts have dots, aliases dashes, paths slashes).
export function commandWords(command) {
  return String(command).split(/[\s'"`;&|()<>{}$=]+/).filter(Boolean)
}

// `/usr/bin/ssh`, `ssh.exe` count; `sshx`, `ssh-keygen` do not.
function isToolWord(word) {
  const base = word.split(/[\\/]/).pop().toLowerCase().replace(/\.exe$/, '')
  return TOOL_WORDS.has(base)
}

// The word, its parts around `@` (`user@host`), each cut at its first `:` (`host:/path`).
function candidates(word) {
  return [word, ...word.split('@')].map((w) => w.split(':')[0].toLowerCase()).filter(Boolean)
}

const targetOf = (s) => ({ id: s.id, label: s.label })

// The protected server a shell line names, UNKNOWN, or null. ssh matches a
// `Host` alias without case, and DNS names have none: both compare lower-cased.
export function commandTarget(command, list) {
  if (!list || typeof command !== 'string') return null
  const words = commandWords(command)
  if (!words.some(isToolWord)) return null
  if (list.unknown) return UNKNOWN
  for (const c of words.flatMap(candidates)) {
    const hit = list.servers.find((s) => lower(s.alias) === c || lower(s.host) === c)
    if (hit) return targetOf(hit)
  }
  return null
}

export function protectedTarget(toolName, toolInput, list) {
  if (!list) return null
  const input = toolInput && typeof toolInput === 'object' ? toolInput : {}
  if (toolName === VPS_RUN_TOOL) {
    if (list.unknown) return UNKNOWN
    const hit = list.servers.find((s) => s.id === input.server_id)
    return hit ? targetOf(hit) : null
  }
  if (SHELL_TOOLS.includes(toolName)) return commandTarget(input.command, list)
  return null
}

// Adds the hooks when the run has a protected server (or an unreadable list).
// `mode` may be a getter (a live session can change mode). `pending` is the
// sidecar's requestId → resolve map; `closed` says no answer can arrive any more.
export function applyServerProtection(options, { raw, mode, pending, send, closed = () => process.stdin.readableEnded, newId = randomUUID }) {
  const list = parseProtectedList(raw)
  if (!list || (!list.unknown && !list.servers.length)) return

  const hook = (event) => async (input, _toolUseId, { signal } = {}) => {
    const target = protectedTarget(input?.tool_name, input?.tool_input, list)
    if (!target) return {}
    const decision = (permissionDecision, reason) => ({
      hookSpecificOutput: { hookEventName: event, permissionDecision, ...(reason ? { permissionDecisionReason: reason } : {}) },
    })
    const tool = input?.tool_name
    const where = target.label ?? 'a protected server'
    const current = input?.permission_mode || (typeof mode === 'function' ? mode() : mode)
    // Don't ask never prompts; refusing without asking is the safe answer.
    if (current === 'dontAsk') {
      send({ type: '_puppeteer_log', level: 'info', text: `${tool} on ${where} was denied: the server has Production protection, and Don't ask mode does not ask.` })
      return decision('deny', protectionDeniedReason(target.label))
    }
    if (closed()) {
      send({ type: '_puppeteer_log', level: 'warn', text: `⚠ ${tool} on ${where} was denied: the session can no longer receive permission answers.` })
      return decision('deny', INPUT_CLOSED_REASON)
    }
    const requestId = newId()
    send({
      type: '_puppeteer_permission_request',
      requestId,
      tool_name: tool,
      tool_input: input?.tool_input,
      tool_use_id: input?.tool_use_id ?? null,
      title: null,
      description: null,
      display_name: null,
      agent_id: input?.agent_id ?? null,
      once_only: true,
      protected_server: { id: target.id, label: target.label },
    })
    const answer = await new Promise((resolve) => {
      pending.set(requestId, resolve)
      if (!signal) return
      // The CLI withdrew the call (turn interrupted, hook timed out): settle it
      // here and drop the dialog everywhere.
      const onAbort = () => {
        if (pending.get(requestId) !== resolve) return // already answered
        pending.delete(requestId)
        resolve({ decision: 'deny', reason: 'Request cancelled' })
        send({ type: '_puppeteer_permission_cancelled', requestId, level: 'info', text: `Permission request for ${tool} on ${where} was withdrawn.` })
      }
      if (signal.aborted) onAbort()
      else signal.addEventListener('abort', onAbort, { once: true })
    })
    if (answer?.decision === 'allow') return decision('allow')
    return decision('deny', answer?.reason || 'Denied by user')
  }

  const settings = { timeout: PROTECTION_TIMEOUT_S, onFailure: 'block' }
  options.hooks = {
    ...options.hooks,
    PreToolUse: [...(options.hooks?.PreToolUse ?? []), { matcher: [...SHELL_TOOLS, VPS_RUN_TOOL].join('|'), ...settings, hooks: [hook('PreToolUse')] }],
    // A skill's `!command` runs a shell line with no Bash call, and an agent can write a skill.
    PreSkillShellCommand: [...(options.hooks?.PreSkillShellCommand ?? []), { ...settings, hooks: [hook('PreSkillShellCommand')] }],
  }
}
