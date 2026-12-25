// Verify before done on Codex, the twin of the Claude sidecar's `Stop` hook
// (sidecar/run-options.mjs verifyOnStopHooks). Codex has no hook the sidecar can
// block a turn's end with, so when a user turn changed files and ran no check,
// the sidecar holds that turn's `result` and starts one more turn on the same
// thread with VERIFY_REASON (the verify round). The user turn then ends once,
// after the verify round, with the usage of both rounds. main.mjs only bridges:
// its item, turn start and turn end paths call the object verifyRound returns.
import { CHECK_COMMANDS, VERIFY_REASON, WRITE_COMMANDS } from './verify-patterns.mjs'

const SHELLS = /^(?:\S*\/)?(?:sh|bash|zsh|dash|ksh)$/
const WRAPPED = /^\s*(\S+)\s+-l?c\s+([\s\S]*)$/

// One shell word, quoted the way codex's shlex_join quotes a script ('…', with
// a quote inside as '"'"' or '\'') or with double quotes (\" and \\ unescaped).
function unquoteWord(text) {
  let word = ''
  let i = 0
  while (i < text.length && !/\s/.test(text[i])) {
    const c = text[i++]
    if (c === "'") {
      const end = text.indexOf("'", i)
      if (end < 0) return null
      word += text.slice(i, end)
      i = end + 1
    } else if (c === '"') {
      for (; i < text.length && text[i] !== '"'; i++) {
        if (text[i] === '\\' && /["\\$`]/.test(text[i + 1] ?? '')) i++
        word += text[i]
      }
      if (i++ >= text.length) return null
    } else if (c === '\\') {
      word += text[i++] ?? ''
    } else {
      word += c
    }
  }
  return word
}

// The script a command runs, so that anchored patterns match what Claude's
// Bash tool would show: one outer `[path/]sh|bash|zsh|dash|ksh -c|-lc <script>`
// removed (codex reports a shell-tool call as `/bin/zsh -lc 'pnpm test'`), the
// script unquoted when quoted. An argv array (older protocol) is unwrapped the
// same way, else joined. PowerShell wrappers are not unwrapped.
export function shellScript(command) {
  if (Array.isArray(command)) {
    const argv = command.map(String)
    return SHELLS.test(argv[0] ?? '') && /^-l?c$/.test(argv[1] ?? '') ? (argv[2] ?? '') : argv.join(' ')
  }
  const text = String(command ?? '')
  const m = WRAPPED.exec(text)
  if (!m || !SHELLS.test(m[1])) return text
  const rest = m[2].trim()
  return /^['"]/.test(rest) ? (unquoteWord(rest) ?? rest) : rest
}

// What a finished item did. A file change counts only once applied; a command
// counts as a check when it ran (red tests still ran), as a write only when it
// succeeded. Declined or unfinished items did nothing. MCP and dynamic tools
// are not counted, as on Claude.
export function itemEffect(item) {
  if (item?.type === 'fileChange') return { edited: item.status === 'completed', checked: false }
  if (item?.type !== 'commandExecution' || !['completed', 'failed'].includes(item.status)) return { edited: false, checked: false }
  const script = shellScript(item.command)
  return {
    edited: item.status === 'completed' && (item.exitCode == null || item.exitCode === 0) && WRITE_COMMANDS.some((re) => re.test(script)),
    checked: CHECK_COMMANDS.some((re) => re.test(script)),
  }
}

// Claude-shaped usage of two rounds added up; one side missing → the other.
const USAGE_KEYS = ['input_tokens', 'output_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens']
export function addUsage(a, b) {
  if (!a || !b) return a || b
  return Object.fromEntries(USAGE_KEYS.map((k) => [k, (a[k] || 0) + (b[k] || 0)]))
}

// The per-user-turn state. `env`: the broker's env (PUPPETEER_VERIFY_ON_STOP,
// set by runs::verify_on_stop); `noTools`: a tool-less session never gets a
// round; `note`: main.mjs's run-log line; `start(text)`: starts the verify round.
export function verifyRound(env, noTools, note, start) {
  const enabled = env.PUPPETEER_VERIFY_ON_STOP === '1' && !noTools
  let turn = { edited: false, checked: false, slash: false }
  // The first round's result while the verify round runs.
  let held = null
  // Stop pressed after the user turn completed, while its result waited.
  let stopped = false
  return {
    // A turn starts. A user turn (`again` false; `call`: its slash call, if any)
    // starts clean and returns true: the caller resets the request budget and
    // the clock. The verify round returns false: both run on across the rounds.
    begin(call, again) {
      if (again) return false
      turn = { edited: false, checked: false, slash: !!call }
      held = null
      stopped = false
      return true
    },
    // An item finished, on this thread or a sub-agent's (same workspace). The
    // verify round's own items never ask for another round.
    item(item) {
      if (!enabled || held) return
      const e = itemEffect(item)
      if (e.edited) turn.edited = true
      if (e.checked) turn.checked = true
    },
    // The turn ended with `result` built. After the verify round: the held
    // round's usage is added and false is returned (emit `result`). After a
    // user turn that needs a reminder: `result` is held, the verify round
    // starts and true is returned (emit nothing). No round after a slash call,
    // a failed or interrupted turn, or once the request budget is spent.
    hold(result, limitHit) {
      if (held) {
        const usage = addUsage(held.usage, result.usage)
        if (usage) result.usage = usage
        held = null
        return false
      }
      if (!enabled || turn.slash || limitHit || result.subtype !== 'success' || !turn.edited || turn.checked) return false
      // Stopped before the round could start: none, and the turn reads as stopped.
      if (stopped) return Object.assign(result, { subtype: 'interrupted', is_error: false }), false
      held = result
      note("Codex changed files and ran no check: asked it once to run the project's checks before it finishes.")
      start(VERIFY_REASON)
      return true
    },
    // The user turn is over, its result still pending (main.mjs turnEnded):
    // a Stop now means no verify round after it.
    stop() { stopped = true },
    // The verify round's turn/start was refused or timed out: the caller ends
    // the turn as the first round left it.
    refused(error) {
      note(`⚠ Could not ask Codex to run checks before finishing (${error?.message || error}); the turn ends as it was.`, 'warn')
    },
  }
}
