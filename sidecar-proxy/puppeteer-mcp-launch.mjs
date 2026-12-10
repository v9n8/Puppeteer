#!/usr/bin/env node
// Puppeteer MCP launcher for a stdio server with secret env (AU-09).
//
// A run's MCP config is passed to the engine CLI on its command line and lands
// in process environments, where any process of the same user can read it. So
// Puppeteer puts no secret in it; a stdio server that needs one is pointed at
// this script:
//
//   puppeteer-mcp-launch.mjs env <server>
//
// It asks the broker to start <server> (a user server's id) through the relay
// (`relay.mjs`, `op:"exec"`): the APP runs the command configured for that
// server in Puppeteer, with the server's secret env in that child's env only,
// and this script relays stdin / stdout / stderr and the exit code. A `-- <cmd>`
// tail (older configs) is ignored: the command always comes from the app.
// No secret ever reaches this process.
//
// HTTP / SSE servers and the conductor no longer use a helper: the app's
// loopback proxy injects their headers (`headers` mode is gone).
//
// Any denial or error → non-zero exit, nothing on stdout.

import { constants } from 'node:os'
import { pathToFileURL } from 'node:url'
import { exec } from './relay.mjs'
import { exitAfterDrain } from './exit-after-drain.mjs'

const EXIT_USAGE = 2
const EXIT_NOT_CONFIGURED = 97
const EXIT_BROKER_UNREACHABLE = 98
const EXIT_DENIED = 99
const EXIT_EXEC_FAILED = 95

const USAGE = 'usage: puppeteer-mcp-launch.mjs env <server>'

const fail = (code, msg) => {
  process.stderr.write(`puppeteer-mcp-launch: ${msg}\n`)
  process.exit(code)
}

/** `{server}` from argv (without node + script), or null. Exported for tests. */
export function parseArgs(argv) {
  const [mode, server, ...rest] = argv
  if (mode !== 'env' || !server || server.startsWith('-')) return null
  // A `-- <command…>` tail is accepted and ignored; anything else is a usage error.
  if (rest.length && rest[0] !== '--') return null
  return { server }
}

/**
 * The relay request for `server`. The command is never sent: the app takes it
 * from the server's saved config.
 * @param {string} server
 * @param {Record<string, string|undefined>} env
 * @param {string} cwd
 */
export function buildRequest(server, env, cwd) {
  const req = {
    op: 'exec',
    project_id: env.PUPPETEER_PROJECT_ID,
    run_id: env.PUPPETEER_RUN_ID || null,
    tool: 'mcp',
    argv: [],
    server,
    cwd,
  }
  // The run's broker secret (inherited from the engine's env); without it the broker denies.
  if (env.PUPPETEER_BROKER_AUTH) req.run_secret = env.PUPPETEER_BROKER_AUTH
  return req
}

/** The launcher's exit code for a relay result. Pure. */
export function exitCodeFor(res) {
  if (res.decision !== 'allow') return EXIT_DENIED
  if (res.failure) return EXIT_EXEC_FAILED
  const { code, signal } = res.exit || {}
  if (signal) return 128 + (constants.signals[signal] || 0)
  return code ?? 0
}

async function main() {
  const parsed = parseArgs(process.argv.slice(2))
  if (!parsed) fail(EXIT_USAGE, USAGE)
  const sock = process.env.PUPPETEER_BROKER_SOCK
  if (!sock || !process.env.PUPPETEER_PROJECT_ID) fail(EXIT_NOT_CONFIGURED, 'broker env missing')
  let cwd = ''
  try {
    cwd = process.cwd()
  } catch {
    // The broker denies a missing cwd with a clear reason.
  }
  let res
  try {
    res = await exec(sock, buildRequest(parsed.server, process.env, cwd))
  } catch {
    fail(EXIT_BROKER_UNREACHABLE, 'credential broker unreachable')
  }
  if (res.decision !== 'allow') process.stderr.write(`puppeteer-mcp-launch: denied: ${res.reason || 'no reason'}\n`)
  else if (res.failure) process.stderr.write(`puppeteer-mcp-launch: the server could not start (${res.failure})\n`)
  exitAfterDrain(exitCodeFor(res))
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main()
