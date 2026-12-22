// The `git` tool of the puppeteer_github MCP server (github-broker-mcp.mjs):
// the git commands that need the network. Codex's command sandbox has no
// network and keeps `.git` read-only, so they cannot run there. This server
// runs outside it, with the run's own git env forwarded by name (env_vars).
// git is confined to Puppeteer's loopback git proxy, whose receive-pack route
// asks the user before a push (Bypass approves), so pushes need no rule here.

import { execFile } from 'node:child_process'
import { statSync } from 'node:fs'
import { posix } from 'node:path'
import { fileURLToPath } from 'node:url'

export const GIT_COMMANDS = ['fetch', 'ls-remote', 'pull', 'push', 'remote show']

// A push waits in the proxy until the user answers (no deadline) and a first
// fetch of a big repo can be slow; Codex cuts a call at tool_timeout_sec (900 s).
const TIMEOUT_MS = 600_000
const MAX_BUFFER = 16 * 1024 * 1024
const MAX_OUTPUT = 200_000
// No hook can live under a regular file, and hook scripts can sit in the
// working tree the sandbox lets the agent write (husky): no repo hook may run
// here. Only the app's own AI-trace hooks may (traceHooksPath).
const HOOKS_OFF = fileURLToPath(import.meta.url)

const SHAPE = 'Pass git arguments as an array of strings (the arguments after git) and, optionally, a project account.'
const NOT_SET_UP = "Puppeteer's git proxy is not set up for this session, so this tool cannot reach a remote."
const UNROUTED = "Puppeteer's git tool reaches only remotes routed through Puppeteer's git proxy: HTTPS URLs on hosts of the project's linked GitHub / GitLab accounts. For another remote, ask the user to run the command in a terminal or a Bypass session."
const LFS = "This repository uses Git LFS. Puppeteer's git tool does not run the repository's git hooks, so a push would not upload the LFS files. Ask the user to push from a terminal."
const SUBMODULES = "Puppeteer's git tool does not go into submodules: a submodule's git dir is picked by a file in the working tree, so its config could run any program outside the sandbox. Ask the user to update submodules from a terminal."

export const gitTool = {
  name: 'git',
  description: 'Run git commands that need the network — fetch, ls-remote, pull, push, remote show — through Puppeteer with the project\'s account. Codex\'s command sandbox blocks git\'s network access (errors like `Failed to connect to 127.0.0.1 port …`), so use this tool for them and run every other git command in the terminal. Pass the arguments after git as separate strings, e.g. ["fetch","origin","pull/123/head:refs/remotes/origin/pr/123"]. A push asks the user in Puppeteer; `[remote rejected] … needs confirmation` means they declined — do not retry. The repository\'s git hooks do not run, and submodules are left alone.',
  inputSchema: {
    type: 'object',
    properties: {
      argv: { type: 'array', items: { type: 'string' }, minItems: 1 },
      account: { type: 'string', description: 'Optional label or username of an enabled account for this project.' },
    },
    required: ['argv'],
    additionalProperties: false,
  },
}

export function gitBinary(platform) {
  return platform === 'win32' ? 'git.exe' : 'git'
}

// The run's GIT_CONFIG_* entry count, or null when git would reject the set.
function runEntryCount(env) {
  const raw = env.GIT_CONFIG_COUNT?.trim()
  if (!raw || !/^\d+$/.test(raw) || Number(raw) > 1000) return null
  const n = Number(raw)
  for (let i = 0; i < n; i++) {
    if (env[`GIT_CONFIG_KEY_${i}`] === undefined || env[`GIT_CONFIG_VALUE_${i}`] === undefined) return null
  }
  return n
}

function proxyBase(env) {
  try {
    return new URL(env.PUPPETEER_PROXY_URL).protocol === 'http:' ? env.PUPPETEER_PROXY_URL.replace(/\/+$/, '') : null
  } catch {
    return null
  }
}

// Names (never values) Codex forwards from its own env to this server. Counted
// from GIT_CONFIG_COUNT, so entries the app inherited stay in place.
export function gitEnvNames(env, platform) {
  const n = runEntryCount(env)
  const pairs = n === null ? [] : Array.from({ length: n }, (_, i) => [`GIT_CONFIG_KEY_${i}`, `GIT_CONFIG_VALUE_${i}`]).flat()
  return [
    ...(n === null ? [] : ['GIT_CONFIG_COUNT', ...pairs]),
    'PUPPETEER_PROXY_URL', 'PUPPETEER_PROXY_TOKEN', 'PUPPETEER_AI_TRACE_GUARD', 'GIT_TERMINAL_PROMPT', 'NO_PROXY', 'no_proxy',
    // A pull may create a merge commit.
    'GIT_AUTHOR_NAME', 'GIT_AUTHOR_EMAIL', 'GIT_COMMITTER_NAME', 'GIT_COMMITTER_EMAIL',
    // Git for Windows needs these; Codex's default list there is unknown.
    ...(platform === 'win32' ? ['SystemRoot', 'USERPROFILE', 'HOMEDRIVE', 'HOMEPATH', 'TEMP', 'TMP', 'PATHEXT', 'ComSpec'] : []),
  ]
}

// Per command: denied long options (a prefix counts: git takes abbreviations),
// denied short letters, and short letters whose value is the rest of the token.
const GLOBAL_LONG = ['config-env', 'exec-path', 'git-dir', 'work-tree', 'namespace', 'super-prefix', 'list-cmds', 'bare']
const RULES = {
  fetch: { long: ['upload-pack', 'update-head-ok', 'submodule-prefix', 'recurse-submodules', 'recurse-submodules-default'], short: 'u', valued: 'jo' },
  'ls-remote': { long: ['upload-pack', 'exec'], short: 'u', valued: 'o' },
  pull: { long: ['upload-pack', 'strategy', 'edit', 'recurse-submodules'], short: 'se', valued: 'XojS', rebase: true },
  push: { long: ['receive-pack', 'exec', 'recurse-submodules'], short: '', valued: 'o' },
}

function deniedOption(token, rules) {
  if (token.startsWith('--')) {
    const eq = token.indexOf('=')
    const name = token.slice(2, eq < 0 ? undefined : eq)
    if (!name) return false
    if ([...GLOBAL_LONG, ...rules.long].some((d) => d.startsWith(name))) return true
    // An interactive rebase runs an editor.
    return Boolean(rules.rebase && eq >= 0 && 'rebase'.startsWith(name) && token.slice(eq + 1).startsWith('i'))
  }
  if (!token.startsWith('-')) return false
  for (let i = 1; i < token.length; i++) {
    const ch = token[i]
    if (ch === 'c' || ch === 'C' || rules.short.includes(ch)) return true
    if (rules.rebase && ch === 'r') return token.slice(i + 1).startsWith('i')
    if (rules.valued.includes(ch)) return false
  }
  return false
}

// null when git may run argv, else the refusal text.
export function checkGitArgv(argv) {
  if (!Array.isArray(argv) || !argv.length || !argv.every((a) => typeof a === 'string' && !a.includes('\0'))) return SHAPE
  const show = argv[0] === 'remote' && argv[1] === 'show'
  if (!show && !RULES[argv[0]]) {
    const name = argv[0] === 'remote' ? argv.slice(0, 2).join(' ') : argv[0]
    return `\`git ${name}\` is not run by this tool. It runs only git commands that need the network: ${GIT_COMMANDS.join(', ')}. Run other git commands in the terminal as usual.`
  }
  for (const token of argv.slice(show ? 2 : 1)) {
    const denied = show ? token.startsWith('-') && token !== '-n' : deniedOption(token, RULES[argv[0]])
    if (denied && /^--recurse-submodules(=|$)/.test(token)) return SUBMODULES
    if (denied) return `The option ${token} is not allowed in this tool: it could change which program, repository or config git uses.`
  }
  return null
}

// A path as start_wiring.rs's sh_path writes it on Windows, with `.`, `..`
// and `//` folded: Rust's Path::join keeps them (the dev shim dir is
// `<crate>/../sidecar-proxy`), Node's join does not. A relative path stays
// relative, so it never equals the absolute app dir.
const shPath = (p) => posix.normalize(p.replace(/^\\\\\?\\(?=[A-Za-z]:)/, '').replace(/\\/g, '/'))

// DV-44's AI-trace hooks: with the guard on, the run's core.hooksPath names
// the app's git-hooks dir (`appHooks`, next to the gh shim), whose pre-push
// refuses commits that carry an AI trace. That value, else null.
function traceHooksPath(env, n, appHooks) {
  if (env.PUPPETEER_AI_TRACE_GUARD !== '1' || !appHooks) return null
  let value = null
  for (let i = 0; i < n; i++) {
    if (env[`GIT_CONFIG_KEY_${i}`].toLowerCase() === 'core.hookspath') value = env[`GIT_CONFIG_VALUE_${i}`]
  }
  return value !== null && shPath(value) === shPath(appHooks) ? value : null
}

// The env of the git child, or null when the run has no git proxy. The added
// entries come after the run's and are command scope, so repo config cannot
// override them: git speaks only http, and any plain-http URL the account
// rewrites do not catch goes to the proxy's /blocked/ path, which answers 404
// (src-tauri/src/runs/broker/proxy/mod.rs) and never leaves the machine.
export function gitChildEnv(env, { account, appHooks, hooksPath = HOOKS_OFF } = {}) {
  const base = proxyBase(env)
  const n = runEntryCount(env)
  if (!base || n === null) return null
  const traceHooks = traceHooksPath(env, n, appHooks)
  const entries = [
    ['protocol.allow', 'never'],
    ['protocol.http.allow', 'always'],
    // Each named: a repo's protocol.<name>.allow would beat the generic key.
    ...['https', 'ssh', 'git', 'file', 'ext', 'fd'].map((p) => [`protocol.${p}.allow`, 'never']),
    [`url.${base}/blocked/.insteadOf`, 'http://'],
    // A submodule's git dir is picked by its `.git` file in the working tree,
    // so git must never run there (runGit also passes --no-recurse-submodules).
    ['submodule.recurse', 'false'],
    ['fetch.recurseSubmodules', 'false'],
    ['push.recurseSubmodules', 'no'],
    // Commands a repo's config can name (as in sidecar-mcp/lib/project.mjs).
    ['core.fsmonitor', 'false'],
    ['core.alternateRefsCommand', ''],
    ['core.hooksPath', traceHooks ?? hooksPath],
  ]
  const child = {
    ...env,
    // LFS files stay pointers: the smudge filter would fetch from any lfs.url.
    GIT_LFS_SKIP_SMUDGE: '1',
    GIT_MERGE_AUTOEDIT: 'no',
    GIT_TERMINAL_PROMPT: '0',
    GIT_CONFIG_COUNT: String(n + entries.length),
  }
  delete child.PUPPETEER_BROKER_AUTH // git never talks to the broker
  if (account) child.PUPPETEER_GIT_ACCOUNT = account // read by the credential helper
  // The hook chain then runs only the AI-trace check (git-hooks/puppeteer-chain.sh).
  if (traceHooks) child.PUPPETEER_GIT_HOOKS_OWN_ONLY = '1'
  entries.forEach(([key, value], i) => {
    child[`GIT_CONFIG_KEY_${n + i}`] = key
    child[`GIT_CONFIG_VALUE_${n + i}`] = value
  })
  return child
}

const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

const dropUserinfo = (text) => text.replace(/\b([a-z][a-z0-9+.-]*:\/\/)[^/@\s]+@/gi, '$1')

// What git printed, minus secrets: URL userinfo goes, the proxy URL becomes
// the real remote, and the run's credentials are redacted. Userinfo goes both
// before the mapping (so the proxy URL is found) and after it (a /blocked/ URL
// becomes the http:// URL the caller typed, userinfo included).
export function cleanGitOutput(text, env) {
  let out = text
  for (const secret of [env.PUPPETEER_PROXY_TOKEN, env.PUPPETEER_BROKER_AUTH]) {
    if (secret) out = out.split(secret).join('[redacted]')
  }
  out = dropUserinfo(out)
  const base = proxyBase(env)
  if (base) {
    out = out.replace(new RegExp(`${escapeRe(base)}/git/(?:@[^/\\s]+/)?([^/\\s]+)/`, 'g'), 'https://$1/')
    out = out.replace(new RegExp(`${escapeRe(base)}/blocked/`, 'g'), 'http://')
  }
  return dropUserinfo(out)
}

function execGit(argv, cwd, env, timeout) {
  return new Promise((resolve) => {
    const child = execFile(gitBinary(process.platform), argv, { cwd, env, timeout, maxBuffer: MAX_BUFFER, windowsHide: true },
      (error, stdout, stderr) => resolve({ error, stdout, stderr }))
    child.stdin.end()
  })
}

const isDir = (dir) => {
  try {
    return statSync(dir).isDirectory()
  } catch {
    return false
  }
}

// Node reports a missing cwd as ENOENT too, like a missing git.
function failureLine(error, cwd) {
  if (error.code === 'ENOENT') return cwd !== undefined && !isDir(cwd) ? `The project folder ${cwd} does not exist.` : 'git was not found on PATH.'
  if (error.code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER') return 'git printed too much output and was stopped.'
  if (error.killed) return 'git did not finish within 10 minutes and was stopped.'
  return typeof error.code === 'number' ? `git exited with code ${error.code}.` : 'git could not complete.'
}

function toResult({ error, stdout, stderr }, env, cwd) {
  const raw = [stdout, stderr].filter(Boolean).join('\n')
  const base = proxyBase(env)
  const unrouted = /transport '[^']*' not allowed/.test(raw) || Boolean(base && raw.includes(`${base}/blocked/`))
  let text = cleanGitOutput(raw, env).trim()
  if (text.length > MAX_OUTPUT) text = `${text.slice(0, MAX_OUTPUT)}\n[output truncated — narrow the command, e.g. give ls-remote a ref pattern]`
  if (!error) return { text: text || 'git finished with no output.', isError: false }
  return { text: [failureLine(error, cwd), text, unrouted ? UNROUTED : ''].filter(Boolean).join('\n'), isError: true }
}

// appHooks: the app's git-hooks dir, next to the gh shim the server runs.
export async function runGit(argv, { cwd, env, account, appHooks } = {}) {
  const refused = checkGitArgv(argv) ?? (account !== undefined && (typeof account !== 'string' || account.includes('\0')) ? SHAPE : null)
  if (refused) return { text: refused, isError: true }
  const childEnv = gitChildEnv(env, { account, appHooks })
  if (!childEnv) return { text: NOT_SET_UP, isError: true }
  if (argv[0] === 'push') {
    // git-lfs uploads objects only from its pre-push hook, which does not run here.
    const lfs = await execGit(['ls-files', '-z', ':(attr:filter=lfs)'], cwd, childEnv, 60_000)
    if (lfs.error) return toResult(lfs, env, cwd)
    if (lfs.stdout) return { text: LFS, isError: true }
  }
  // The command line beats every recursion setting, of any scope, on any git
  // version; the entries above also cover push and pull's checkout.
  const args = argv[0] === 'fetch' || argv[0] === 'pull' ? [argv[0], '--no-recurse-submodules', ...argv.slice(1)] : argv
  return toResult(await execGit(args, cwd, childEnv, TIMEOUT_MS), env, cwd)
}
