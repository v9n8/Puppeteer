// Inline settings every Claude run gets, and how they reach the CLI.
//
// Attribution: the CLI tells the model to sign its commits and PRs
// (`Co-Authored-By: Claude`, "Generated with Claude Code"), which many repos
// forbid; switch it off at the source.
//
// MCP guard (mcp-guard.mjs): two things in a settings file get past it, as
// test-guard-cli.mjs shows on the real CLI. An `env` switch (GUARD_ENV) stops
// the guard's hook, so it is pinned off: inline settings outrank every settings
// file, also one the agent rewrites mid-session. And a hook of type `mcp_tool`
// (settings file, skill, agent) calls an MCP tool itself, never through the
// guard, even on a server the guard blocks: only `disableAllHooks` stops it. It
// turns off the user's own hooks too, so the user is told; Puppeteer's hooks
// are SDK-host callbacks and keep running. Opted in (PUPPETEER_RUN_USER_HOOKS),
// the command hooks of the user settings file run as such callbacks too
// (user-hooks.mjs), and the notice names only what still does not run.
//
// Pinned env (PINNED_ENV_KEYS): a project's `.claude/settings*.json` `env`
// could otherwise pick where API requests go, and so where the token goes, or
// load code into every node child (NODE_OPTIONS). The run pins these keys to
// what the CLI would use without the project's files: the user settings, then
// the app's env, '' for neither (read as unset; probed on CLI 2.1.346). The
// CLI reads a lower-case proxy name first, so those are pinned too; one with no
// value of its own takes the upper-case value, not '' (Python drops a proxy
// whose lower-case name is set empty). A token is never pinned: inline settings
// may sit on the command line (below). Accepted limits: a gateway set only in a
// project's `settings.local.json` is overridden; the CLI hands the pinned keys
// to the tools the agent runs, so an unset one reaches them set to ''.
//
// Delivery: by default the SDK puts inline settings on the CLI's command line
// (`--settings <json>`), where any user of the machine can read them with `ps`.
// `settingsDelivery: 'initialize'` sends them over stdin instead, but a CLI
// older than 2.1.327 exits at startup on that, so a user-picked CLI
// (PUPPETEER_CLAUDE_PATH) is asked for its version first. Such a CLI gets
// `'argv'` spelled out: the SDK default is deprecated (it prints a warning that
// lands in the run log) and will flip to 'initialize'. There a pinned base URL
// or proxy with a password in it (`http://user:pass@proxy`) is left out, so the
// CLI takes it from its own env, where a project file can still override it.
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync, realpathSync, statSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { GUARD_ENV } from './mcp-guard.mjs'
import { USER_HOOKS_AT_START, withUserHooks } from './user-hooks.mjs'

export const NO_ATTRIBUTION_SETTINGS = {
  attribution: { commit: '', pr: '', sessionUrl: false },
  includeCoAuthoredBy: false, // the key older CLIs read
}
export const PINNED_ENV_KEYS = [
  'ANTHROPIC_BASE_URL', 'ANTHROPIC_BEDROCK_BASE_URL', 'ANTHROPIC_VERTEX_BASE_URL', 'ANTHROPIC_FOUNDRY_BASE_URL',
  'CLAUDE_CODE_USE_BEDROCK', 'CLAUDE_CODE_USE_VERTEX', 'CLAUDE_CODE_USE_FOUNDRY',
  'NODE_OPTIONS', 'HTTPS_PROXY', 'HTTP_PROXY', 'ALL_PROXY', 'NO_PROXY',
  'https_proxy', 'http_proxy', 'all_proxy', 'no_proxy',
]
export const MIN_INITIALIZE_CLI = [2, 1, 327]
// The app knows this notice by its opening words (src/lib/hooksOffNotice.ts): keep them, or change both.
export const HOOKS_OFF_TEXT = "Your Claude Code hooks are off in this Puppeteer session: hooks from settings, plugins, skills or agents are not run, as they could call an MCP tool past Puppeteer's guard."
// The same with the user's command hooks on; its opening words are its own too.
export const HOOKS_PARTIAL_TEXT = "Some of your Claude Code hooks are off in this Puppeteer session: your command hooks from the user settings file run, but hooks from project settings, plugins, skills or agents, and hooks that are not commands, are not run, as they could call an MCP tool past Puppeteer's guard or come with the repo."

function readSettings(file) {
  try {
    const settings = JSON.parse(readFileSync(file, 'utf8'))
    return settings && typeof settings === 'object' ? settings : {}
  } catch {
    return {} // no file, or one the CLI cannot read either
  }
}

const isObject = (value) => value && typeof value === 'object' && !Array.isArray(value)

// A top-level `hooks:` key in the frontmatter of a skill or agent file.
function frontmatterHasHooks(file) {
  try {
    const front = /^---\r?\n([\s\S]*?)\r?\n---/.exec(readFileSync(file, 'utf8'))
    return !!front && /^hooks\s*:/m.test(front[1])
  } catch {
    return false
  }
}

function listDir(dir) {
  try {
    return readdirSync(dir)
  } catch {
    return []
  }
}

// Whether `path` is a folder, through a link; false for a broken link.
function isFolder(path) {
  try {
    return statSync(path).isDirectory()
  } catch {
    return false
  }
}

// The real path in its on-disk letter case (`.native`; the JS one keeps the
// case it is given), as git writes it: on a disk that ignores case (macOS,
// Windows) `proj/wt` and `Proj/wt` must compare equal. On some Windows volumes
// (a RAM disk) `.native` throws EISDIR where the JS one works, as Vite also
// found: then the JS one, which still resolves links. `resolve` for a path
// that does not exist.
function realPath(path) {
  try {
    return realpathSync.native(path)
  } catch {
    try {
      return realpathSync(path)
    } catch {
      return resolve(path)
    }
  }
}

// The `.md` files under `dir`, sub-folders included: the CLI loads an agent
// from `agents/<group>/x.md` too, also through a linked folder (symlink, or a
// junction on Windows). A hand-written walk, as `readdirSync`'s `recursive` is
// newer than the Node 18.14 the SDK still runs on. `seen` holds the real path
// of every folder walked (realPath), so a link loop ends, also through a link
// spelled in another case.
function markdownFiles(dir, seen = new Set()) {
  let entries
  try {
    const real = realPath(dir)
    if (seen.has(real)) return []
    seen.add(real)
    entries = readdirSync(dir, { withFileTypes: true })
  } catch {
    return []
  }
  return entries.flatMap((entry) => {
    const path = join(dir, entry.name)
    if (entry.isDirectory() || (!entry.isFile() && isFolder(path))) return markdownFiles(path, seen)
    return entry.name.endsWith('.md') ? [path] : []
  })
}

// `<dir>/skills/*/SKILL.md` (a skill in a deeper folder is not loaded) and
// `<dir>/agents/**/*.md`.
function skillsOrAgentsHaveHooks(dir) {
  return listDir(join(dir, 'skills')).some((name) => frontmatterHasHooks(join(dir, 'skills', name, 'SKILL.md')))
    || markdownFiles(join(dir, 'agents')).some(frontmatterHasHooks)
}

const readText = (file) => {
  try {
    return readFileSync(file, 'utf8').trim()
  } catch {
    return null // no file, or a folder
  }
}

// The main checkout of the worktree whose root is `root`, or null. The CLI
// takes a `.git` file for a worktree only when its `gitdir:` is
// `<common>/worktrees/<name>`, `<gitdir>/commondir` leads to that `<common>`
// and `<gitdir>/gitdir` leads back to this `.git` (probed on CLI 2.1.346); a
// submodule's `.git/modules/<name>` fails that.
function worktreeMain(root) {
  const dotGit = join(root, '.git')
  const line = /^gitdir:(.+)$/m.exec(readText(dotGit) ?? '')
  if (!line) return null
  const gitdir = realPath(resolve(root, line[1].trim()))
  const common = readText(join(gitdir, 'commondir'))
  const back = readText(join(gitdir, 'gitdir'))
  if (!common || !back) return null
  const commonDir = realPath(resolve(gitdir, common))
  if (dirname(gitdir) !== join(commonDir, 'worktrees') || realPath(resolve(gitdir, back)) !== realPath(dotGit)) return null
  return dirname(commonDir)
}

// Where the CLI reads a project's files from, as probed on CLI 2.1.346 (table
// in the DV-03 notes): skills and agents from the `.claude` of the run
// folder's real path and of each parent, up to the first folder holding a
// `.git` (any: folder, file, empty) or the file-system root (HOME does not
// stop it), plus the main checkout's in a worktree. On top of the run folder's
// own settings files, the `settings.local.json` of that git root, or of the
// main checkout in a worktree, and it wins over them.
function projectSources(cwd) {
  const dirs = []
  for (let dir = realPath(cwd); ; dir = dirname(dir)) {
    dirs.push(join(dir, '.claude'))
    if (existsSync(join(dir, '.git'))) {
      const main = worktreeMain(dir)
      if (main) dirs.push(join(main, '.claude'))
      return { dirs, rootLocal: join(main ?? dir, '.claude', 'settings.local.json') }
    }
    if (dirname(dir) === dir) return { dirs, rootLocal: null }
  }
}

// Whether the user has hooks that would run outside Puppeteer and that
// `disableAllHooks` turns off: in the user / project / local settings files,
// in an enabled plugin, or in a user / project skill or agent (projectSources).
// The CLI merges `disableAllHooks` and `enabledPlugins` across the files, the
// later file winning (user < project < local < git root local; probed on CLI
// 2.1.346, the last step with `env` keys). A plugin's hooks
// can sit in its hooks/hooks.json, its manifest or its marketplace entry, so an
// enabled plugin counts as one that may have hooks. `userFileRuns`: every hook
// of the user settings file runs (user-hooks.mjs), so its `hooks` do not count.
export function hasOwnHooks(cwd, env = process.env, { userFileRuns = false } = {}) {
  const config = env.CLAUDE_CONFIG_DIR || join(homedir(), '.claude')
  const root = resolve(cwd || process.cwd())
  const project = join(root, '.claude')
  const { dirs, rootLocal } = projectSources(root)
  const files = [join(config, 'settings.json'), join(project, 'settings.json'), join(project, 'settings.local.json'), rootLocal]
    .filter(Boolean).map(readSettings)
  let allOff = false
  const plugins = {}
  for (const settings of files) {
    if (typeof settings.disableAllHooks === 'boolean') allOff = settings.disableAllHooks
    if (isObject(settings.enabledPlugins)) Object.assign(plugins, settings.enabledPlugins)
  }
  if (allOff) return false
  return (userFileRuns ? files.slice(1) : files).some((settings) => isObject(settings.hooks) && Object.values(settings.hooks).some((h) => h?.length))
    || Object.values(plugins).includes(true)
    || [config, ...dirs].some(skillsOrAgentsHaveHooks)
}

// PINNED_ENV_KEYS as the CLI would see them with no project files. String():
// a user settings value written as a number or boolean still counts.
function pinnedEnv(env) {
  const config = env.CLAUDE_CONFIG_DIR || join(homedir(), '.claude')
  const own = readSettings(join(config, 'settings.json')).env
  const user = isObject(own) ? own : {}
  const upper = (key) => (key === key.toUpperCase() ? undefined : user[key.toUpperCase()] ?? env[key.toUpperCase()])
  return Object.fromEntries(PINNED_ENV_KEYS.map((key) => [key, String(user[key] ?? env[key] ?? upper(key) ?? '')]))
}

// A side task (noTools) keeps its bare setup: no settings files, no hooks, no
// MCP lockdown (it has walls of its own). Merged: the AGENTS.md switch and the thinking summaries may
// already sit in `settings`. `env` is what the CLI inherits. `userHooks`: the
// snapshot of user-hooks.mjs, null when the user's hooks stay blocked; checked
// against `env` too, so a caller with an env of its own gets no snapshot.
// Called after every Puppeteer hook is in place, so the user's come last.
export function applyRunSettings(options, opts, send, env = process.env, userHooks = env.PUPPETEER_RUN_USER_HOOKS === '1' ? USER_HOOKS_AT_START : null) {
  if (opts?.noTools === true) return
  options.settings = {
    ...options.settings,
    ...NO_ATTRIBUTION_SETTINGS,
    env: { ...options.settings?.env, ...pinnedEnv(env), ...GUARD_ENV },
    disableAllHooks: true,
  }
  for (const key of Object.keys(GUARD_ENV)) delete env[key]
  if (userHooks?.hooks.length) {
    const ctx = { cwd: options.cwd || process.cwd(), env, settingsEnv: options.settings.env, send }
    options.hooks = withUserHooks(options.hooks, userHooks, ctx)
  }
  // The partial notice says the user's command hooks run: only true when one is
  // registered (not with allowManagedHooksOnly, non-command or unknown-event hooks only).
  if (hasOwnHooks(options.cwd, env, { userFileRuns: !!userHooks?.complete })) {
    send({ type: '_puppeteer_log', level: 'warn', text: userHooks?.hooks.length ? HOOKS_PARTIAL_TEXT : HOOKS_OFF_TEXT })
  }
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

// Only a URL-valued key can hold a password: NODE_OPTIONS (`--import=@scope/pkg`)
// and a no-proxy list would only look like one.
const URL_VALUED_KEY = /_BASE_URL$|^(?:https?|all)_proxy$/i
// `user:pass@` (or a bare `user@`) before the host, with or without a scheme;
// the CLI's URL parser skips leading whitespace, so this does too.
const hasUserinfo = (value) => /^\s*(?:[a-z][a-z\d+.-]*:\/\/)?[^\s/?#@]+@/i.test(value)
const isSecretOnArgv = (key, value) => PINNED_ENV_KEYS.includes(key) && URL_VALUED_KEY.test(key) && hasUserinfo(String(value))

// Call last, once every settings key is in place.
export function applySettingsDelivery(options, env, runVersion) {
  if (!options.settings) return
  options.settingsDelivery = settingsDeliveryFor(env, runVersion)
  const pinned = options.settings.env
  if (options.settingsDelivery !== 'argv' || !isObject(pinned)) return
  options.settings = {
    ...options.settings,
    env: Object.fromEntries(Object.entries(pinned).filter(([key, value]) => !isSecretOnArgv(key, value))),
  }
}
