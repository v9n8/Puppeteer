// Inline settings every Claude run gets, and how they reach the CLI.
//
// Attribution: the CLI tells the model to sign its commits and PRs
// (`Co-Authored-By: Claude`, "Generated with Claude Code"), which many repos
// forbid; switch it off at the source.
//
// Delivery: by default the SDK puts inline settings on the CLI's command line
// (`--settings <json>`), where any user of the machine can read them with `ps`.
// `settingsDelivery: 'initialize'` sends them over stdin instead, but a CLI
// older than 2.1.327 exits at startup on that, so a user-picked CLI
// (PUPPETEER_CLAUDE_PATH) is asked for its version first. Such a CLI gets
// `'argv'` spelled out: the SDK default is deprecated (it prints a warning that
// lands in the run log) and will flip to 'initialize'.
import { execFileSync } from 'node:child_process'

export const NO_ATTRIBUTION_SETTINGS = {
  attribution: { commit: '', pr: '', sessionUrl: false },
  includeCoAuthoredBy: false, // the key older CLIs read
}
export const MIN_INITIALIZE_CLI = [2, 1, 327]

// A side task (noTools) keeps its bare setup. Merged: the AGENTS.md switch and
// the thinking summaries may already sit in `settings`.
export function applyRunSettings(options, opts) {
  if (opts?.noTools === true) return
  options.settings = { ...options.settings, ...NO_ATTRIBUTION_SETTINGS }
}

// `claude --version` prints "2.1.346 (Claude Code)": the first x.y.z, or null.
export function parseCliVersion(text) {
  const m = /(\d+)\.(\d+)\.(\d+)/.exec(String(text ?? ''))
  return m ? m.slice(1, 4).map(Number) : null
}

// One spawn per path and sidecar process, a failed one included: a CLI that
// hangs on `--version` costs its 5 s once, not on every query.
export function cachedByPath(run) {
  const byPath = new Map()
  return (path) => {
    if (!byPath.has(path)) {
      try {
        byPath.set(path, { text: run(path) })
      } catch (error) {
        byPath.set(path, { error })
      }
    }
    const hit = byPath.get(path)
    if (hit.error) throw hit.error
    return hit.text
  }
}

// No shell: a `.cmd` shim (npm global on Windows) cannot start this way,
// throws, and so keeps the settings on the command line.
const runClaudeVersion = cachedByPath((path) => execFileSync(path, ['--version'], {
  encoding: 'utf8', timeout: 5000, windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'],
}))

function atLeast(version, min) {
  for (let i = 0; i < min.length; i++) {
    if (version[i] !== min[i]) return version[i] > min[i]
  }
  return true
}

// 'initialize' (over stdin) or 'argv' (on the command line).
export function settingsDeliveryFor(env, runVersion = runClaudeVersion) {
  const path = env.PUPPETEER_CLAUDE_PATH
  if (!path) return 'initialize' // the bundled CLI is new enough
  let version
  try {
    version = parseCliVersion(runVersion(path))
  } catch {
    // A failed probe only means the settings go on the command line, which
    // every CLI version reads; the run itself reports a CLI that cannot start.
    return 'argv'
  }
  return version && atLeast(version, MIN_INITIALIZE_CLI) ? 'initialize' : 'argv'
}

// Call last, once every settings key is in place.
export function applySettingsDelivery(options, env, runVersion) {
  if (!options.settings) return
  options.settingsDelivery = settingsDeliveryFor(env, runVersion)
}
