// Shared by the tests that drive a REAL agent CLI (test-guard-cli.mjs; the
// Codex sidecar may import it too). No dependencies, no engine knowledge:
// - a throwaway world under the OS temp dir, so the CLI never touches the
//   user's real config, home or projects;
// - an env with only what a process needs to start, so no real API key or
//   token of the outer shell reaches the CLI;
// - the calls log of guard-mcp-server.mjs, and a small case runner.
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

// `<root>/{home,config,cwd,mcp}`: home and config dir of the CLI, the run's
// folder, and the log dir of the MCP servers.
export function makeWorld(prefix) {
  const root = mkdtempSync(join(tmpdir(), prefix))
  const world = { root, home: join(root, 'home'), config: join(root, 'config'), cwd: join(root, 'cwd'), mcp: join(root, 'mcp') }
  for (const dir of [world.home, world.config, world.cwd, world.mcp]) mkdirSync(dir)
  return world
}

// Windows keeps the CLI running a moment after the session ends: retry.
export function removeWorld(world) {
  rmSync(world.root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
}

// Kept from the outer env, matched case-insensitively (Windows has `Path`):
// how to find programs (the Claude CLI needs Git Bash on Windows) and the
// system folders Windows processes expect.
const KEPT = new Set(['PATH', 'PATHEXT', 'SYSTEMROOT', 'WINDIR', 'COMSPEC', 'SYSTEMDRIVE', 'PROGRAMFILES', 'CLAUDE_CODE_GIT_BASH_PATH'])

// The env of a CLI run inside `world`: everything a home-relative lookup can
// reach points into it.
export function baseEnv(world, from = process.env) {
  const env = {}
  for (const [key, value] of Object.entries(from)) {
    if (KEPT.has(key.toUpperCase()) && value !== undefined) env[key] = value
  }
  return {
    ...env,
    HOME: world.home,
    USERPROFILE: world.home,
    APPDATA: join(world.home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(world.home, 'AppData', 'Local'),
    TMPDIR: world.root,
    TEMP: world.root,
    TMP: world.root,
  }
}

// What really ran on the guard MCP servers: `<server> <tool> <from>` lines.
export function readCalls(mcpDir) {
  try {
    return readFileSync(join(mcpDir, 'calls.log'), 'utf8').split('\n').filter(Boolean)
  } catch {
    return [] // nothing ran
  }
}

// A case that could not decide (the positive control did not run, the CLI did
// not start): never read as green.
export class Inconclusive extends Error {}

// Collects names from every runCases call in this process; never reset, so the
// recap is one combined list (pure cases and CLI cases of one test file).
const failedCaseNames = []

// Runs `cases` ({ name: async (...args) => string | void }) in order. A case
// passes, fails, or is inconclusive (counted as failed); what it returns is
// printed as a note. Returns the process exit code.
export async function runCases(cases, ...args) {
  let failed = 0
  for (const [name, fn] of Object.entries(cases)) {
    try {
      const note = await fn(...args)
      console.log(`ok   ${name}`)
      if (note) console.log(`     note: ${note}`)
    } catch (e) {
      failed++
      failedCaseNames.push(name)
      console.log(`${e instanceof Inconclusive ? 'note' : 'FAIL'} ${name}\n     ${e instanceof Inconclusive ? 'inconclusive: ' : ''}${e.message}`)
    }
  }
  const total = Object.keys(cases).length
  console.log(failed ? `\n${failed} of ${total} failed or inconclusive` : `\nall ${total} passed`)
  return failed ? 1 : 0
}

// One line naming every case counted as failed or inconclusive across all
// runCases calls so far, '' when none. For a test that prints more after the
// summary: a log kept by its tail still names the failing case.
export function failedCasesLine() {
  return failedCaseNames.length ? `FAILED or inconclusive (${failedCaseNames.length}): ${failedCaseNames.join(' | ')}` : ''
}
