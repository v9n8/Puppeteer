// Puppeteer gh/glab/aws/az/terraform shim core (AU-07).
//
// A tiny wrapper placed at the FRONT of the sidecar PATH under the names
// `gh`/`glab`/`aws`/`az`/`terraform`. Every invocation asks the Puppeteer broker
// (over the app-wide Unix socket, or a named pipe `\\.\pipe\…` on Windows — both
// are a path for `net.createConnection`) to run the call. The APP picks the real
// binary, builds its env and spawns it with the project's credentials in that
// child's env only; this shim relays stdin / stdout / stderr and the exit code
// (`relay.mjs`). No credential ever reaches this process.
//
// Hard rules (frozen):
//   - NEVER log/write credentials anywhere (no console, no stderr, no file).
//   - Fail-closed: any misconfiguration/denial/error => non-zero exit.
//   - `resolveReal` (used by the ssh shim) self-excludes the shim dir from PATH
//     so a shim never re-invokes itself.

import path from 'node:path'
import fs from 'node:fs'
import { Readable } from 'node:stream'
import { exec, signalExitCode } from './relay.mjs'
import { exitAfterDrain } from './exit-after-drain.mjs'
import { aiTraceHits, readCapped } from './shim-ai-trace.mjs'

// Distinct exit codes so failures are debuggable without leaking anything.
const EXIT_NOT_CONFIGURED = 97 // broker env missing
const EXIT_BROKER_UNREACHABLE = 98 // could not talk to broker
const EXIT_DENIED = 99 // broker denied by policy / fail-closed
const EXIT_REAL_NOT_FOUND = 96 // real tool not on the app's PATH
const EXIT_EXEC_FAILED = 95 // spawning the real binary failed

/**
 * Resolve the real tool binary by scanning PATH with the shim's own
 * directory removed, so we never re-invoke the shim. On Windows a bare name
 * only runs with a PATHEXT extension (`gh.exe`), tried in PATHEXT order in each
 * directory as cmd does; the shim's own `gh.cmd` is skipped with its directory.
 * @param {string} tool
 * @param {{pathValue?: string, dir?: string, platform?: string, pathext?: string, runnable?: (candidate: string) => boolean}} [opts]
 * @returns {string|null}
 */
export function resolveReal(tool, opts = {}) {
  const platform = opts.platform ?? process.platform
  const p = platform === 'win32' ? path.win32 : path.posix
  const runnable = opts.runnable ?? ((c) => isRunnable(c, platform))
  const names = platform === 'win32'
    ? (opts.pathext ?? process.env.PATHEXT ?? '.COM;.EXE;.BAT;.CMD')
        .split(';')
        .filter(Boolean)
        .map((ext) => tool + ext.toLowerCase())
    : [tool]
  const dirs = pathWithoutDir(opts.pathValue ?? process.env.PATH, opts.dir ?? shimDir(), platform)
    .split(p.delimiter)
  for (const d of dirs) {
    if (!d) continue
    for (const name of names) {
      const candidate = p.join(d, name)
      if (runnable(candidate)) return candidate
    }
  }
  return null
}

function isRunnable(candidate, platform) {
  try {
    if (platform === 'win32') return fs.statSync(candidate).isFile()
    fs.accessSync(candidate, fs.constants.X_OK)
    return true
  } catch {
    return false
  }
}

/**
 * The shim's own directory (process.argv[1] is the shim script path).
 * @returns {string}
 */
function shimDir() {
  return path.resolve(path.dirname(process.argv[1] || ''))
}

/**
 * PATH with the shim dir removed, so `resolveReal` never finds a shim.
 * Windows paths compare case-insensitively, and an entry may be quoted.
 * @param {string|undefined} pathValue
 * @param {string} dir
 * @param {string} [platform]
 * @returns {string}
 */
export function pathWithoutDir(pathValue, dir, platform = process.platform) {
  const win = platform === 'win32'
  const p = win ? path.win32 : path.posix
  const key = (d) => (win ? p.resolve(d.replaceAll('"', '')).toLowerCase() : p.resolve(d))
  const own = key(dir)
  return (pathValue || '')
    .split(p.delimiter)
    .map((d) => (win ? d.replaceAll('"', '') : d))
    .filter((d) => d && key(d) !== own)
    .join(p.delimiter)
}

/**
 * Drop any `--profile <name>` / `--profile=<name>` tokens from an `aws` argv.
 *
 * Inside a run the account is decided by the broker (the project's linked AWS
 * account), never by a CLI flag: the app injects that account's credentials.
 * A stray `--profile foo` would make the real `aws` look `foo` up in the
 * sandbox config (which only holds `[default]`) and fail with "The config
 * profile (foo) could not be found". The broker picks the enabled account the
 * flag names instead, and the flag is dropped.
 * @param {string[]} argv
 * @returns {{argv: string[], stripped: boolean}}
 */
export function stripAwsProfileArgs(argv) {
  const out = []
  let stripped = false
  let profile = null
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (a === '--profile') {
      stripped = true
      if (i + 1 < argv.length) profile = argv[++i] // also drop the value token
      continue
    }
    if (a.startsWith('--profile=')) {
      stripped = true
      profile = a.slice('--profile='.length)
      continue
    }
    out.push(a)
  }
  return { argv: out, stripped, profile }
}

/**
 * The `op:"exec"` request for this call. Pure. terraform's external-code scan
 * runs in the app, on the dir it runs terraform in (`terraform-scan-cli.mjs`).
 * `env` is the caller's whole env: the app keeps only what its allowlist
 * allows, and never takes PATH, proxy or CA settings from it.
 * @param {string} tool
 * @param {string[]} rawArgv arguments after the tool name
 * @param {Record<string, string|undefined>} env
 * @param {string} cwd
 */
export function buildExecRequest(tool, rawArgv, env, cwd) {
  // aws: drop `--profile` before building the request, so the broker judges
  // the exact argv that runs. Left in, its value reads as a positional and a
  // read-only op name (`ec2 --profile describe-instances terminate-instances`)
  // would be checked instead of the one that runs.
  const awsProfile = tool === 'aws' ? stripAwsProfileArgs(rawArgv) : null
  const argv = awsProfile ? awsProfile.argv : rawArgv
  const req = {
    op: 'exec',
    project_id: env.PUPPETEER_PROJECT_ID,
    // The app-wide broker serves many runs from one socket; run_id tells
    // it which run's modal to route an `Ask` to. Absent → every request is denied.
    run_id: env.PUPPETEER_RUN_ID || null,
    tool,
    argv,
    cwd,
    env: Object.fromEntries(Object.entries(env).filter(([, v]) => typeof v === 'string')),
  }
  // Proves the request comes from that run: any process of the user can name
  // a run id. Without it the broker denies.
  if (env.PUPPETEER_BROKER_AUTH) req.run_secret = env.PUPPETEER_BROKER_AUTH
  if (tool === 'gh' || tool === 'glab') {
    // The command may pick one of the project's enabled accounts
    // (`PUPPETEER_GIT_ACCOUNT=work gh ...`); unset → the default account.
    req.account = gitAccountSelector(env)
  }
  if (tool === 'aws' || tool === 'terraform') {
    // `PUPPETEER_AWS_ACCOUNT=prod aws ...`, or `aws --profile <label|profile>`.
    req.aws_account = cloudAccountSelector(env, 'PUPPETEER_AWS_ACCOUNT')
    const profile = awsProfile?.profile
    if (profile && profile.trim()) req.aws_profile = profile.trim()
  }
  if (tool === 'az' || tool === 'terraform') {
    req.azure_account = cloudAccountSelector(env, 'PUPPETEER_AZURE_ACCOUNT')
  }
  return { req, profileStripped: Boolean(awsProfile?.stripped) }
}

/**
 * Entry point for a shim. `tool` is 'gh', 'glab', 'aws', 'az', or 'terraform'.
 * @param {string} tool
 */
export async function run(tool) {
  const sock = process.env.PUPPETEER_BROKER_SOCK
  if (!sock || !process.env.PUPPETEER_PROJECT_ID) {
    process.stderr.write(
      `puppeteer: broker not configured — ${tool} unavailable in this run\n`,
    )
    process.exit(EXIT_NOT_CONFIGURED)
  }
  let cwd = ''
  try {
    cwd = process.cwd()
  } catch {
    // The broker denies a missing cwd with a clear reason.
  }
  const { req, profileStripped } = buildExecRequest(tool, process.argv.slice(2), process.env, cwd)
  const stdin = await scanForAiTraces(req, process.env, cwd)

  // az / terraform(azurerm): watch stderr so an Azure "MFA required" rejection
  // can be explained — the real CLI's advice (`az logout`/`az login`) does not
  // apply inside a run, whose login lives in Puppeteer's managed account dir.
  let azure = false
  let mfaRequired = false
  let tail = ''
  let res
  try {
    res = await exec(sock, req, {
      stdin,
      onDecision: (d) => {
        azure = Boolean(d.azure)
        // The broker picked the account a `--profile` names; say which.
        if (d.decision === 'allow' && profileStripped && d.aws_account_label) {
          process.stderr.write(
            `puppeteer: aws — using the project's AWS account "${d.aws_account_label}" (--profile handled by Puppeteer)\n`,
          )
        }
      },
      onStderr: (chunk) => {
        if (!azure || mfaRequired) return
        // Keep a short rolling tail so a marker split across chunks still matches.
        tail = (tail + chunk.toString('utf8')).slice(-4096)
        if (azureMfaRequired(tail)) mfaRequired = true
      },
    })
  } catch (e) {
    process.stderr.write(brokerUnreachableMessage(tool, e, process.env.PUPPETEER_CODEX_GH_MCP))
    process.exit(EXIT_BROKER_UNREACHABLE)
  }
  exitAfterDrain(exitCodeFor(tool, res, (msg) => process.stderr.write(msg), mfaRequired))
}

/**
 * gh / glab in a run with the AI-trace guard on: add the traces the command
 * would post to `req.ai_trace_hits` (the broker then denies it). Returns the
 * stdin to relay: the bytes read for the scan, or undefined (process.stdin,
 * untouched — a read command's stdin is never read before the decision).
 * @param {{tool: string, argv: string[], ai_trace_hits?: string[]}} req
 * @param {Record<string, string|undefined>} env
 * @param {string} cwd
 * @param {NodeJS.ReadableStream} [input]
 */
export async function scanForAiTraces(req, env, cwd, input = process.stdin) {
  if ((req.tool !== 'gh' && req.tool !== 'glab') || env.PUPPETEER_AI_TRACE_GUARD !== '1') return undefined
  let buffered
  const hits = await aiTraceHits(req.tool, req.argv, {
    cwd,
    readFile: (p) => fs.readFileSync(p, 'utf8'),
    readStdin: async () => {
      buffered = await readCapped(input)
      return buffered.toString('utf8')
    },
  })
  if (hits?.length) req.ai_trace_hits = hits
  return buffered ? Readable.from([buffered]) : undefined
}

/**
 * The line for a broker connection that failed. EPERM / EACCES on the socket
 * means a command sandbox (Codex without network access) refused it, which the
 * generic line would leave unexplained. Pure.
 * @param {string} tool
 * @param {unknown} err
 * @param {string} [githubMcp]
 */
export function brokerUnreachableMessage(tool, err, githubMcp) {
  const code = /** @type {{code?: unknown}|undefined} */ (err)?.code
  if (code === 'EPERM' || code === 'EACCES') {
    if (tool === 'gh' && githubMcp) {
      return `puppeteer: gh — the command sandbox blocks the broker socket. Use the Puppeteer GitHub tool (${githubMcp} / gh) for this command.\n`
    }
    return (
      `puppeteer: ${tool} — the command sandbox blocks the Puppeteer credential broker (fail-closed). ` +
      'In Codex, allow network access for this project (sandbox_workspace_write.network_access) or use Bypass.\n'
    )
  }
  return `puppeteer: broker unreachable — ${tool} denied (fail-closed)\n`
}

/**
 * The shim's exit code for a relay result, writing any message through
 * `say`. Pure.
 * @param {string} tool
 * @param {{decision: string, reason?: string, exit?: {code: number|null, signal: string|null}, failure?: string}} res
 * @param {(msg: string) => void} say
 * @param {boolean} [mfaRequired]
 */
export function exitCodeFor(tool, res, say, mfaRequired = false) {
  if (!res || res.decision !== 'allow') {
    say(`puppeteer: ${tool} — ${(res && res.reason) || 'denied by policy'}\n`)
    return EXIT_DENIED
  }
  if (res.failure === 'not_found') {
    say(`puppeteer: real ${tool} not found on the app's PATH (install it to use this run)\n`)
    return EXIT_REAL_NOT_FOUND
  }
  if (res.failure === 'batch_refused') {
    say(`puppeteer: real ${tool} is a batch file; Puppeteer does not run one with credentials\n`)
    return EXIT_DENIED
  }
  if (res.failure || !res.exit) {
    say(`puppeteer: failed to exec ${tool}\n`)
    return EXIT_EXEC_FAILED
  }
  if (mfaRequired) say(AZURE_MFA_HINT)
  // Propagate the real binary's exit code; a signal maps to 128 + n as a shell reports it.
  return signalExitCode(res.exit.signal) ?? res.exit.code ?? 1
}

/**
 * The account a command picked via PUPPETEER_GIT_ACCOUNT (label, username or id of
 * an enabled account), or null for the default. Pure.
 * @param {Record<string, string|undefined>} env
 * @returns {string|null}
 */
export function gitAccountSelector(env) {
  const v = (env.PUPPETEER_GIT_ACCOUNT || '').trim()
  return v === '' ? null : v
}

/**
 * The cloud account a command picked via `envName` (PUPPETEER_AWS_ACCOUNT /
 * PUPPETEER_AZURE_ACCOUNT), or null for the default. Pure.
 * @param {Record<string, string|undefined>} env
 * @param {string} envName
 * @returns {string|null}
 */
export function cloudAccountSelector(env, envName) {
  const v = (env[envName] || '').trim()
  return v === '' ? null : v
}

export const AZURE_MFA_HINT =
  'puppeteer: az — Azure requires multi-factor authentication (MFA) for this operation, ' +
  'but the linked Azure account session was signed in without MFA. Do NOT run ' +
  '`az logout`/`az login` here: ask the user to open Puppeteer → Settings → Azure and ' +
  'click "Sign in" on the linked account (it now forces MFA), then retry.\n'

/**
 * Does Azure CLI / azurerm stderr say the token lacks MFA? AADSTS50076 /
 * AADSTS50079 come from Entra ID; RequestDisallowedByAzure is ARM's mandatory
 * MFA enforcement for create/update/delete.
 * @param {string} text
 */
export function azureMfaRequired(text) {
  return (
    /AADSTS5007[69]\b/.test(text) ||
    (/RequestDisallowedByAzure/.test(text) && /\bMFA\b/.test(text))
  )
}
