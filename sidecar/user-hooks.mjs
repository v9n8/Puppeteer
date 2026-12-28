// The user's own command hooks, run by the sidecar (opt-in: the broker sets
// PUPPETEER_RUN_USER_HOOKS=1 when Settings › "Block my own hooks in Claude
// sessions" is off; `runs::user_hooks`). Every Claude run keeps
// `disableAllHooks: true` (run-settings.mjs), since a hook of type `mcp_tool`
// calls an MCP tool past Puppeteer's guard. So the CLI runs no settings-file
// hook, and this module runs the trusted ones itself, as SDK-host callbacks.
//
// Trusted = the `type: "command"` hooks of the user settings file
// (`<CLAUDE_CONFIG_DIR or ~/.claude>/settings.json`), the one hasOwnHooks
// reads. A project's files come with the repo, and plugins, skills and agents
// may hold `mcp_tool` hooks: none of them run. The file is read once, when the
// sidecar starts (USER_HOOKS_AT_START): a hook written into it mid-session is
// not run by this sidecar; the next fresh sidecar of the session (a non-warm
// turn, `runs::warm_idle`) reads the file again, as `claude --resume` does.
//
// A hook runs as the CLI runs one: through the shell, the hook input as JSON on
// stdin, in the session folder, CLAUDE_PROJECT_DIR set, killed after its
// `timeout` (seconds, 60 by default). It stays in the sidecar's process group,
// so the broker's kill of that group (stop, quit) ends it with the run; a
// timeout, an abort or the sidecar's exit kills its process tree (the shell's
// children too). Limit: a process the shell started in the background
// (`watcher &`) moves to init once the shell exits, out of that tree; it is
// only ended by the broker's group kill (stop, quit) or main.mjs's orphan
// teardown, and the hook's pipes are closed so it cannot hold the hook open.
// Exit 0 prints JSON hook output, or plain text that UserPromptSubmit adds
// as context (SessionStart too, should a later CLI call it back; also output
// that starts with `{` but is not JSON, with a warning); exit 2 blocks, with
// stderr as the reason. Anything else is skipped with one warning that names
// the hook by a short command only (never its env, input or output). A hook
// never fails the turn. Not supported (the CLI's own extras): `once`, and the
// wake-up of an `asyncRewake` hook, which runs in the background like `async`.
// Nor SessionStart / SessionEnd hooks (UNSUPPORTED_SDK_EVENTS).

import { execFile, execFileSync, spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'

// The events the SDK's `hooks` option takes: HOOK_EVENTS of
// @anthropic-ai/claude-agent-sdk (sdk.d.ts). Copied, as the app's frontend
// tests import run-settings.mjs without the sidecar's packages;
// test-user-hooks.mjs fails when the SDK's list changes.
export const SDK_HOOK_EVENTS = Object.freeze([
  'PreToolUse', 'PostToolUse', 'PostToolUseFailure', 'PostToolBatch', 'Notification', 'UserPromptSubmit',
  'UserPromptExpansion', 'SessionStart', 'SessionEnd', 'Stop', 'StopFailure', 'Interrupt', 'SubagentStart',
  'SubagentStop', 'PreCompact', 'PostCompact', 'PreModelSwitch', 'PostModelSwitch', 'PermissionRequest',
  'PermissionDenied', 'Setup', 'TeammateIdle', 'TaskCreated', 'TaskCompleted', 'Elicitation', 'ElicitationResult',
  'ConfigChange', 'WorktreeCreate', 'WorktreeRemove', 'InstructionsLoaded', 'CwdChanged', 'FileChanged',
  'DirectoryAdded', 'MessageDisplay', 'PreSkillShellCommand',
])
// Events the SDK takes but the CLI never calls back for: a probe on CLI
// 2.1.346 and 2.1.352 (2026-12-28) saw no SessionStart or SessionEnd callback
// over a start and two resumes, while UserPromptSubmit and Stop ran each turn.
// Their hooks are not loaded, so the file is incomplete and the notice says so.
const UNSUPPORTED_SDK_EVENTS = ['SessionStart', 'SessionEnd']
export const DEFAULT_TIMEOUT_S = 60
// The SDK's own limit on a matcher (seconds) sits past ours, so our kill and
// warning come first.
const SDK_TIMEOUT_MARGIN_S = 5
const KILL_GRACE_MS = 1000
const STDOUT_CAP = 1024 * 1024
const STDERR_CAP = 64 * 1024
const SHORT_COMMAND = 80
// The output keys the SDK takes from a hook (SyncHookJSONOutput).
const OUTPUT_KEYS = ['continue', 'stopReason', 'suppressOutput', 'systemMessage', 'decision', 'reason', 'hookSpecificOutput']
const TEXT_IS_CONTEXT = new Set(['UserPromptSubmit', 'SessionStart'])

const isObject = (value) => !!value && typeof value === 'object' && !Array.isArray(value)

function readUserSettings(env) {
  const file = join(env.CLAUDE_CONFIG_DIR || join(homedir(), '.claude'), 'settings.json')
  try {
    const settings = JSON.parse(readFileSync(file, 'utf8'))
    return isObject(settings) ? settings : {}
  } catch {
    return {} // no file, or one the CLI cannot read either: no hooks
  }
}

const timeoutOf = (value) => (typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : DEFAULT_TIMEOUT_S)

// `{ hooks: [{ event, matcher?, command, timeoutS, background? }], complete }`:
// `complete` = every hook of the file is in `hooks` (none skipped), so the
// file needs no "some hooks are off" notice.
export function loadUserHooks(env = process.env) {
  const settings = readUserSettings(env)
  const byEvent = isObject(settings.hooks) ? settings.hooks : {}
  const hasAny = Object.values(byEvent).some((list) => list?.length)
  if (settings.disableAllHooks === true || settings.allowManagedHooksOnly === true) return { hooks: [], complete: !hasAny }
  const hooks = []
  let complete = true
  for (const [event, matchers] of Object.entries(byEvent)) {
    if (!Array.isArray(matchers)) {
      if (matchers?.length) complete = false
      continue
    }
    const known = SDK_HOOK_EVENTS.includes(event) && !UNSUPPORTED_SDK_EVENTS.includes(event)
    for (const entry of matchers) {
      for (const hook of Array.isArray(entry?.hooks) ? entry.hooks : []) {
        if (!known || hook?.type !== 'command' || typeof hook.command !== 'string' || !hook.command.trim()) {
          complete = false
          continue
        }
        hooks.push({
          event,
          ...(typeof entry.matcher === 'string' && entry.matcher ? { matcher: entry.matcher } : {}),
          command: hook.command,
          timeoutS: timeoutOf(hook.timeout),
          ...(hook.async === true || hook.asyncRewake === true ? { background: true } : {}),
        })
      }
    }
  }
  return { hooks, complete }
}

// Taken when the sidecar starts (main.mjs imports run-settings.mjs, which
// imports this): null with the flag unset.
export const USER_HOOKS_AT_START = process.env.PUPPETEER_RUN_USER_HOOKS === '1' ? loadUserHooks(process.env) : null

// What may be a secret in a hook's command, each part up to the value
// replaced by `…`: the password of a URL; the value of a header or JSON key
// whose name says it holds one (`Authorization: Bearer x`, `"token":"x"`), or
// after `Bearer` / `Basic`; the value of such a flag (`--token x`,
// `--api-key=x`; not `-p x`); the password of `-u user:pass`; every
// `NAME=value`, also at the start of a quoted `sh -c "…"`; and a long opaque
// string with a digit and a letter (`ghp_…`, `sk-…`), which plain words and
// paths seldom are. A value written as `$(…)` (not nested, so an unclosed one
// stops at the next paren) or in backticks is hidden whole.
// The name parts around SECRET_WORD are bounded: unbounded, a long run of
// `[\w-]` made the match backtrack in quadratic time (seconds for 100 KB).
const SECRET_WORD = '(?:token|key|secret|passw(?:or)?d|auth|cookie)'
const NAME_PART = '[\\w-]{0,64}'
const SUBST = '\\$\\([^()]*\\)|`[^`]*`'
const VALUE = `(?:"[^"]*"|'[^']*'|${SUBST}|[^\\s"']+)`
const MASKS = [
  [/(\b[a-z][a-z\d+.-]{0,31}:\/\/)[^\s/?#@]+@/gi, '$1…@'],
  [new RegExp(`((?<![\\w-])${NAME_PART}${SECRET_WORD}${NAME_PART}["']?:\\s*["']?(?:(?:Bearer|Basic|Token|Digest)\\s+)?)(?:(?<=")[^"\\s][^"]*|(?<=')[^'\\s][^']*|[^\\s"']+)`, 'gi'), '$1…'],
  [/\b((?:Bearer|Basic) +)[^\s"']+/g, '$1…'],
  [new RegExp(`((?:^|\\s)--?${NAME_PART}${SECRET_WORD}${NAME_PART}(?:=|\\s+))(?!-)${VALUE}`, 'gi'), '$1…'],
  [new RegExp(`((?:^|\\s)(?:-[uU]|--user|--proxy-user)(?:=|\\s+)["']?[^\\s"':]*:)(?:${SUBST}|[^\\s"']+)`, 'g'), '$1…'],
  [/((?:^|[\s;&|(?"'`])[A-Za-z_]\w*=)(?:"[^"]*"|'[^']*'|\$\([^()]*\)|`[^`]*`|[^\s"';&|)`]*)/g, '$1…'],
  [/[\w-]{24,}/g, (run) => (/\d/.test(run) && /[A-Za-z]/.test(run) ? '…' : run)],
]

// One line, at most SHORT_COMMAND characters, what may be a secret left out
// first (MASKS), so a cut never shows the start of one.
export function shortCommand(command) {
  let line = String(command).replace(/\s+/g, ' ').trim()
  for (const [pattern, replacement] of MASKS) line = line.replace(pattern, replacement)
  return line.length > SHORT_COMMAND ? `${line.slice(0, SHORT_COMMAND - 1)}…` : line
}

// One warning about `hook`, which it names by its short command only.
function warn(send, hook, what) {
  try {
    send({ type: '_puppeteer_log', level: 'warn', text: `Your Claude Code hook "${shortCommand(hook.command)}" (${hook.event}) ${what}.` })
  } catch {
    // The broker went away: nobody is left to tell, and the turn goes on.
  }
}

// One warning for a hook whose result is dropped; the callback then returns {}.
function skipped(send, hook, what) {
  warn(send, hook, `${what}; it was skipped`)
  return {}
}

// Hook children still running, killed when the sidecar exits.
const running = new Set()
process.on('exit', () => {
  for (const child of running) killTree(child, true)
})

// `pid` and every process below it, children before their parent, from the
// `ps -A -o pid=,ppid=` table. Just `pid` when ps gave nothing.
export function processTree(pid, psText) {
  const children = new Map()
  for (const line of String(psText ?? '').split('\n')) {
    const [child, parent] = line.trim().split(/\s+/).map(Number)
    if (!child || !Number.isInteger(parent)) continue
    if (!children.has(parent)) children.set(parent, [])
    children.get(parent).push(child)
  }
  const tree = []
  const seen = new Set()
  const walk = (p) => {
    seen.add(p)
    for (const c of children.get(p) ?? []) if (!seen.has(c)) walk(c)
    tree.push(p)
  }
  walk(pid)
  return tree
}

const PS_ARGS = ['-A', '-o', 'pid=,ppid=']
const signalAll = (pids, signal) => {
  for (const pid of pids) {
    try {
      process.kill(pid, signal)
    } catch {
      // ESRCH: that process already ended.
    }
  }
}

// Node has reaped the hook's shell: its pid may be another process's by now.
const isReaped = (child) => child.exitCode !== null || child.signalCode !== null

// The hook and whatever its shell started. A hook is not given a process
// group of its own (that would take it out of the sidecar's, which the broker
// kills), so on POSIX the tree is walked: the pids are taken once, as a
// killed parent's children move to init. On Windows `taskkill /T` walks it.
// `now` (the sidecar exits): SIGKILL at once, synchronously. A reaped shell is
// not signalled, nor anything found under its pid: its own children already
// moved to init when it exited, so what sits there now belongs to a reuse.
function killTree(child, now = false) {
  if (isReaped(child)) return
  if (process.platform === 'win32') {
    execFile('taskkill', ['/pid', String(child.pid), '/T', '/F'], { windowsHide: true }, () => {
      // Fails only when the tree is already gone.
    })
    return
  }
  if (now) {
    let table = ''
    try {
      table = execFileSync('ps', PS_ARGS, { encoding: 'utf8', timeout: 2000 })
    } catch {
      // No ps: the hook itself is still killed.
    }
    return signalAll(processTree(child.pid, table), 'SIGKILL')
  }
  execFile('ps', PS_ARGS, { encoding: 'utf8', timeout: 2000 }, (error, table) => {
    if (isReaped(child)) return
    const pids = processTree(child.pid, error ? '' : table)
    signalAll(pids, 'SIGTERM')
    const notReaped = () => pids.filter((pid) => pid !== child.pid || !isReaped(child))
    setTimeout(() => signalAll(notReaped(), 'SIGKILL'), KILL_GRACE_MS).unref()
  })
}

// Git Bash on Windows, as the CLI runs its hooks there (runs::git_bash sets
// the path for Claude runs); `/bin/sh` elsewhere.
const shellFor = (env) => (process.platform === 'win32' ? env.CLAUDE_CODE_GIT_BASH_PATH || true : true)

// `{ code, signal, stdout, stderr }`, `{ timedOut }`, `{ aborted }` or
// `{ failed }` (could not start). Never rejects.
function runCommand(command, stdin, { cwd, env, timeoutS, signal }) {
  return new Promise((resolve) => {
    if (signal?.aborted) return resolve({ aborted: true })
    let child
    try {
      child = spawn(command, { cwd, env, shell: shellFor(env), windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] })
    } catch {
      return resolve({ failed: true })
    }
    running.add(child)
    let stdout = ''
    let stderr = ''
    let done = false
    const finish = (result) => {
      if (done) return
      done = true
      clearTimeout(timer)
      signal?.removeEventListener('abort', onAbort)
      resolve(result)
    }
    // Resolved at once; the kill finishes in the background (SIGKILL after the grace).
    // The pipes are closed too: a process the shell left in the background
    // (`watcher &`) may hold them open after the shell exited.
    const stop = (result) => {
      killTree(child)
      for (const pipe of [child.stdin, child.stdout, child.stderr]) pipe.destroy()
      finish(result)
    }
    const timer = setTimeout(stop, timeoutS * 1000, { timedOut: true })
    const onAbort = () => stop({ aborted: true })
    signal?.addEventListener('abort', onAbort, { once: true })
    child.stdout.setEncoding('utf8').on('data', (chunk) => {
      if (stdout.length < STDOUT_CAP) stdout += chunk.slice(0, STDOUT_CAP - stdout.length)
    })
    child.stderr.setEncoding('utf8').on('data', (chunk) => {
      if (stderr.length < STDERR_CAP) stderr += chunk.slice(0, STDERR_CAP - stderr.length)
    })
    // A hook that never reads its input closes stdin early (EPIPE): not a failure.
    child.stdin.on('error', () => {})
    child.on('error', () => {
      running.delete(child)
      finish({ failed: true })
    })
    child.on('close', (code, signalName) => {
      running.delete(child)
      finish({ code, signal: signalName, stdout, stderr })
    })
    child.stdin.end(stdin)
  })
}

// What an exit 2 means on `event`, as the CLI reads it; null = nothing to
// block (the CLI only shows stderr to the user).
function blockingOutput(event, reason) {
  switch (event) {
    case 'PreToolUse':
      return { hookSpecificOutput: { hookEventName: event, permissionDecision: 'deny', permissionDecisionReason: reason } }
    case 'PermissionRequest':
      return { hookSpecificOutput: { hookEventName: event, decision: { behavior: 'deny', message: reason } } }
    case 'UserPromptSubmit':
    case 'Stop':
    case 'SubagentStop':
    case 'PostToolUse':
    case 'PostToolUseFailure':
      return { decision: 'block', reason }
    default:
      return null
  }
}

// The callback result for a finished run of `hook`.
function hookOutput(hook, result, send) {
  if (result.aborted) return {} // the turn was interrupted: not the hook's fault
  if (result.failed) return skipped(send, hook, 'could not start')
  if (result.timedOut) return skipped(send, hook, `timed out after ${hook.timeoutS} s`)
  if (result.code === 2) {
    const reason = result.stderr.trim() || `Blocked by your hook "${shortCommand(hook.command)}"`
    return blockingOutput(hook.event, reason) ?? skipped(send, hook, 'exited with code 2')
  }
  if (result.code !== 0) return skipped(send, hook, result.code === null ? `was stopped (${result.signal})` : `exited with code ${result.code}`)
  const text = result.stdout.trim()
  if (text.startsWith('{')) {
    let parsed
    try {
      parsed = JSON.parse(text)
    } catch {
      // As the CLI documents for output that is not JSON (inferred, not probed).
      warn(send, hook, 'printed output that is not valid JSON; used as text')
    }
    if (isObject(parsed)) return Object.fromEntries(OUTPUT_KEYS.filter((key) => key in parsed).map((key) => [key, parsed[key]]))
  }
  if (text && TEXT_IS_CONTEXT.has(hook.event)) return { hookSpecificOutput: { hookEventName: hook.event, additionalContext: text } }
  return {}
}

// Run `hook` for one event. `ctx`: `cwd` (session folder), `env` (what the CLI
// inherits), `settingsEnv` (the run's inline `env`, which the CLI also gives
// its hooks), `send`. Never rejects.
export async function runCommandHook(hook, input, { cwd, env, settingsEnv, send }, signal) {
  try {
    const childEnv = { ...env, ...settingsEnv, CLAUDE_PROJECT_DIR: cwd }
    const result = await runCommand(hook.command, JSON.stringify(input ?? {}), { cwd, env: childEnv, timeoutS: hook.timeoutS, signal })
    return hookOutput(hook, result, send)
  } catch {
    return skipped(send, hook, 'could not start')
  }
}

// `hooks` plus one matcher per user hook, after the ones already there. A
// background hook (`async`) is started and not waited for; its output is not read.
export function withUserHooks(hooks, snapshot, ctx) {
  if (!snapshot?.hooks?.length) return hooks
  const merged = { ...hooks }
  for (const hook of snapshot.hooks) {
    const callback = async (input, _toolUseID, options) => {
      if (!hook.background) return runCommandHook(hook, input, ctx, options?.signal)
      void runCommandHook(hook, input, ctx)
      return {}
    }
    merged[hook.event] = [
      ...(merged[hook.event] ?? []),
      { ...(hook.matcher ? { matcher: hook.matcher } : {}), hooks: [callback], timeout: hook.timeoutS + SDK_TIMEOUT_MARGIN_S },
    ]
  }
  return merged
}
