#!/usr/bin/env node
// Deterministic tests of the user's own command hooks (user-hooks.mjs) and how
// applyRunSettings (run-settings.mjs) merges them and picks the notice. The
// hooks are real child processes: node scripts written to a temp folder, run
// through the shell as the CLI would. test-guard-cli.mjs proves on the real
// CLI that the MCP guard still holds with them on.
//
// Run: node test-user-hooks.mjs   (from the sidecar/ dir)

import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import assert from 'node:assert/strict'
import { HOOK_EVENTS } from '@anthropic-ai/claude-agent-sdk'
import {
  DEFAULT_TIMEOUT_S,
  SDK_HOOK_EVENTS,
  loadUserHooks,
  processTree,
  runCommandHook,
  shortCommand,
  withUserHooks,
} from './user-hooks.mjs'
import { HOOKS_OFF_TEXT, HOOKS_PARTIAL_TEXT, applyRunSettings } from './run-settings.mjs'
import { withRoutingCeiling } from './routing-hook.mjs'
import { withLargeMcpResults } from './large-result-hook.mjs'
import { applyMcpLockdown } from './mcp-guard.mjs'

const here = dirname(fileURLToPath(import.meta.url))
// Forward slashes: the same command runs in /bin/sh, cmd.exe and Git Bash.
const fwd = (path) => path.replaceAll('\\', '/')
const NODE = fwd(process.execPath)
const noSend = () => assert.fail('nothing to report')
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// A hook script in `dir`; `body` runs once stdin is read, with `stdin` (text).
let scripts = 0
function hookScript(dir, body) {
  const file = join(dir, `hook-${++scripts}.mjs`)
  writeFileSync(file, `import { writeFileSync, appendFileSync, renameSync } from 'node:fs'
import { spawn } from 'node:child_process'
void writeFileSync; void appendFileSync; void renameSync; void spawn
let stdin = ''
process.stdin.setEncoding('utf8')
process.stdin.on('data', (c) => { stdin += c })
process.stdin.on('end', () => {
${body}
})
`)
  return `"${NODE}" "${fwd(file)}"`
}
const printing = (dir, text) => hookScript(dir, `process.stdout.write(${JSON.stringify(text)})`)
const exiting = (dir, code, stderr = '') => hookScript(dir, `process.stderr.write(${JSON.stringify(stderr)}); process.exitCode = ${code}`)
// A hook that starts a child of its own (stdio ignored, so only a kill ends
// it), writes `[hook pid, child pid]` to `pidFile` and waits.
const withChild = (dir, pidFile) => hookScript(dir, `const kid = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], { stdio: 'ignore' })
writeFileSync(${JSON.stringify(`${pidFile}.tmp`)}, JSON.stringify([process.pid, kid.pid])); renameSync(${JSON.stringify(`${pidFile}.tmp`)}, ${JSON.stringify(pidFile)})
setTimeout(() => {}, 30000)`)

async function inTempDir(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'user-hooks-'))
  mkdirSync(join(dir, '.git'))
  try {
    return await fn(dir)
  } finally {
    await removeDir(dir)
  }
}

// rmSync's maxRetries never covers the folder itself being busy: Node's rimraf
// throws a first EBUSY on it at once. On Windows a killed hook's shell may
// still hold it as its working folder for a moment after taskkill, so that is
// waited out here, bounded so a shell that never dies still fails the test.
async function removeDir(dir) {
  for (const end = Date.now() + 5000; ; await sleep(100)) {
    try {
      return rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    } catch (e) {
      if (e.code !== 'EBUSY' || Date.now() >= end) throw e
    }
  }
}

const writeJson = (path, obj) => {
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, JSON.stringify(obj))
}
const commandHooks = (event, command, extra = {}) => ({ hooks: { [event]: [{ hooks: [{ type: 'command', command, ...extra }] }] } })

// One hook run: what the callback returned and what it sent.
async function run(dir, event, command, { input = {}, timeoutS = DEFAULT_TIMEOUT_S, env = process.env, signal, cwd = dir } = {}) {
  const sent = []
  const out = await runCommandHook({ event, command, timeoutS }, { hook_event_name: event, ...input }, { cwd, env, send: (m) => sent.push(m) }, signal)
  return { out, sent }
}
const warnings = (sent) => sent.filter((m) => m.type === '_puppeteer_log' && m.level === 'warn').map((m) => m.text)

// Whether `pid` still runs; a killed child may need a moment to be reaped.
async function goneWithin(pid, ms) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(25)) {
    try {
      process.kill(pid, 0)
    } catch {
      return true
    }
  }
  return false
}
async function waitForFile(file, ms) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(25)) if (existsSync(file)) return readFileSync(file, 'utf8')
  throw new Error(`${file} never appeared`)
}

// User matchers in `hooks`: theirs carry the hook's `timeout` + 5 (withUserHooks).
const userMatchers = (hooks) => Object.values(hooks ?? {}).flat().filter((m) => typeof m.timeout === 'number')

const tests = {
  'the events the user hooks take are the SDK\'s HOOK_EVENTS'() {
    assert.deepEqual([...SDK_HOOK_EVENTS], [...HOOK_EVENTS])
  },

  'a command hook of the user settings file is loaded with its matcher and timeout'() {
    return inTempDir((dir) => {
      writeJson(join(dir, 'settings.json'), {
        hooks: {
          PreToolUse: [{ matcher: 'Bash', hooks: [{ type: 'command', command: 'echo a' }, { type: 'command', command: 'echo b', timeout: 5 }] }],
          Stop: [{ hooks: [{ type: 'command', command: 'echo c', timeout: 0 }] }],
        },
      })
      const snapshot = loadUserHooks({ CLAUDE_CONFIG_DIR: dir })
      assert.deepEqual(snapshot, {
        complete: true,
        hooks: [
          { event: 'PreToolUse', matcher: 'Bash', command: 'echo a', timeoutS: 60 },
          { event: 'PreToolUse', matcher: 'Bash', command: 'echo b', timeoutS: 5 },
          { event: 'Stop', command: 'echo c', timeoutS: 60 },
        ],
      })
      assert.equal(DEFAULT_TIMEOUT_S, 60)
      const hooks = withUserHooks(undefined, snapshot, { cwd: dir, env: {}, send: noSend })
      assert.deepEqual(hooks.PreToolUse.map((m) => [m.matcher, m.hooks.length, m.timeout]), [['Bash', 1, 65], ['Bash', 1, 10]])
      assert.deepEqual(hooks.Stop.map((m) => ['matcher' in m, m.timeout]), [[false, 65]])
    })
  },

  'CLAUDE_CONFIG_DIR wins over the home folder'() {
    return inTempDir((dir) => {
      const home = { HOME: process.env.HOME, USERPROFILE: process.env.USERPROFILE }
      writeJson(join(dir, 'config', 'settings.json'), commandHooks('Stop', 'from-config'))
      writeJson(join(dir, 'home', '.claude', 'settings.json'), commandHooks('Stop', 'from-home'))
      process.env.HOME = process.env.USERPROFILE = join(dir, 'home')
      try {
        assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: join(dir, 'config') }).hooks.map((h) => h.command), ['from-config'])
        assert.deepEqual(loadUserHooks({}).hooks.map((h) => h.command), ['from-home'])
      } finally {
        for (const [key, value] of Object.entries(home)) {
          if (value === undefined) delete process.env[key]
          else process.env[key] = value
        }
      }
    })
  },

  'hooks that are not commands, unknown events and empty commands are skipped'() {
    return inTempDir((dir) => {
      const others = ['mcp_tool', 'http', 'prompt', 'agent', 'weird'].map((type) => ({ type, command: 'echo x', server: 's', tool: 't', url: 'http://x', prompt: 'p' }))
      writeJson(join(dir, 'settings.json'), {
        hooks: {
          PostToolUse: [{ hooks: [...others, { command: 'no type' }, { type: 'command' }, { type: 'command', command: '  ' }] }],
          NotAnEvent: [{ hooks: [{ type: 'command', command: 'echo y' }] }],
          Stop: 'not a list',
        },
      })
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: false })
      writeJson(join(dir, 'settings.json'), { hooks: { NotAnEvent: [{ hooks: [{ type: 'command', command: 'echo y' }] }], Stop: [{ hooks: [{ type: 'command', command: 'ok' }] }] } })
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [{ event: 'Stop', command: 'ok', timeoutS: 60 }], complete: false })
    })
  },

  // The CLI never calls the SDK callback of these two (AG-03 probe, CLI 2.1.346 / 2.1.352).
  'SessionStart and SessionEnd hooks are not loaded and leave the file incomplete'() {
    return inTempDir((dir) => {
      writeJson(join(dir, 'settings.json'), { hooks: { ...commandHooks('SessionStart', 'echo s').hooks, ...commandHooks('UserPromptSubmit', 'echo u').hooks } })
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [{ event: 'UserPromptSubmit', command: 'echo u', timeoutS: 60 }], complete: false })
      writeJson(join(dir, 'settings.json'), commandHooks('SessionEnd', 'echo e'))
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: false })
    })
  },

  'a file that turns hooks off, or a missing or broken file, gives no hook'() {
    return inTempDir((dir) => {
      const file = join(dir, 'settings.json')
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: true }, 'no file')
      writeFileSync(file, '{broken')
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: true }, 'broken file')
      writeJson(file, { hooks: {} })
      assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: true }, 'no hooks')
      for (const off of [{ disableAllHooks: true }, { allowManagedHooksOnly: true }]) {
        writeJson(file, { ...off, ...commandHooks('Stop', 'echo x') })
        assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: false }, JSON.stringify(off))
        writeJson(file, { ...off })
        assert.deepEqual(loadUserHooks({ CLAUDE_CONFIG_DIR: dir }), { hooks: [], complete: true }, JSON.stringify(off))
      }
    })
  },

  'hooks in the project\'s files are never run'() {
    return inTempDir((dir) => {
      mkdirSync(join(dir, 'config'))
      const cwd = join(dir, 'app')
      for (const file of [join(cwd, '.claude', 'settings.json'), join(cwd, '.claude', 'settings.local.json'), join(dir, '.claude', 'settings.local.json')]) {
        writeJson(file, commandHooks('PreToolUse', 'echo project'))
      }
      const env = { CLAUDE_CONFIG_DIR: join(dir, 'config') }
      const snapshot = loadUserHooks(env)
      assert.deepEqual(snapshot, { hooks: [], complete: true })
      const options = { cwd }
      const sent = []
      applyRunSettings(options, {}, (m) => sent.push(m), env, snapshot)
      assert.equal(options.hooks, undefined)
      assert.deepEqual(sent.map((m) => m.text), [HOOKS_OFF_TEXT], 'no user hook runs, and the project hooks still do not')
    })
  },

  async 'the hooks are read once: a later edit of the file runs nothing new'() {
    await inTempDir(async (dir) => {
      const marker = join(dir, 'marker.txt')
      const mark = (text) => hookScript(dir, `appendFileSync(${JSON.stringify(marker)}, ${JSON.stringify(text)})`)
      writeJson(join(dir, 'settings.json'), commandHooks('Stop', mark('A')))
      const snapshot = loadUserHooks({ CLAUDE_CONFIG_DIR: dir })
      writeJson(join(dir, 'settings.json'), commandHooks('Stop', mark('B')))
      const hooks = withUserHooks(undefined, snapshot, { cwd: dir, env: process.env, send: noSend })
      assert.deepEqual(await hooks.Stop[0].hooks[0]({ hook_event_name: 'Stop' }, undefined, { signal: new AbortController().signal }), {})
      assert.equal(readFileSync(marker, 'utf8'), 'A')
      // The sidecar's own snapshot (USER_HOOKS_AT_START) is taken at start.
      const code = `const { applyRunSettings } = await import(${JSON.stringify(pathToFileURL(join(here, 'run-settings.mjs')).href)})
const { writeFileSync } = await import('node:fs')
writeFileSync(process.argv[1], JSON.stringify({ hooks: { Stop: [{ hooks: [{ type: 'command', command: 'later' }] }], PreToolUse: [{ hooks: [{ type: 'command', command: 'later' }] }] } }))
const options = { cwd: process.argv[2] }
applyRunSettings(options, {}, () => {})
process.stdout.write(JSON.stringify(Object.fromEntries(Object.entries(options.hooks ?? {}).map(([k, v]) => [k, v.length]))))`
      writeJson(join(dir, 'settings.json'), commandHooks('Stop', 'at-start'))
      const child = spawnSync(process.execPath, ['--input-type=module', '-e', code, join(dir, 'settings.json'), dir], {
        encoding: 'utf8', windowsHide: true, env: { ...process.env, CLAUDE_CONFIG_DIR: dir, PUPPETEER_RUN_USER_HOOKS: '1' },
      })
      assert.equal(child.status, 0, child.stderr)
      assert.deepEqual(JSON.parse(child.stdout), { Stop: 1 })
    })
  },

  async 'a hook gets the input on stdin, runs in the session folder and knows CLAUDE_PROJECT_DIR'() {
    await inTempDir(async (dir) => {
      const seen = join(dir, 'seen.json')
      const cwd = join(dir, 'session')
      mkdirSync(cwd)
      const command = hookScript(dir, `writeFileSync(${JSON.stringify(seen)}, JSON.stringify({ stdin, cwd: process.cwd(), project: process.env.CLAUDE_PROJECT_DIR, pinned: process.env.PINNED_X }))`)
      const input = { tool_name: 'Bash', tool_input: { command: 'ls' }, session_id: 's' }
      const sent = []
      const out = await runCommandHook({ event: 'PreToolUse', command, timeoutS: 60 }, { hook_event_name: 'PreToolUse', ...input }, { cwd, env: process.env, settingsEnv: { PINNED_X: 'pinned' }, send: (m) => sent.push(m) })
      assert.deepEqual(out, {})
      assert.deepEqual(sent, [])
      const got = JSON.parse(readFileSync(seen, 'utf8'))
      assert.deepEqual(JSON.parse(got.stdin), { hook_event_name: 'PreToolUse', ...input })
      const real = (p) => fwd(p).toLowerCase().replace(/^\/private/, '')
      assert.equal(real(got.cwd), real(cwd))
      assert.equal(got.project, cwd)
      assert.equal(got.pinned, 'pinned', 'the run\'s inline env reaches the hook, as the CLI gives it to its own hooks')
    })
  },

  async 'exit 0 with JSON passes the hook output fields through'() {
    await inTempDir(async (dir) => {
      const fields = {
        continue: false,
        stopReason: 'stop',
        suppressOutput: true,
        systemMessage: 'msg',
        decision: 'block',
        reason: 'why',
        hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'ask' },
      }
      const { out, sent } = await run(dir, 'PreToolUse', printing(dir, `  ${JSON.stringify({ ...fields, extra: 1, async: true })}\n`))
      assert.deepEqual(out, fields)
      assert.deepEqual(sent, [])
    })
  },

  async 'plain text on UserPromptSubmit and SessionStart is added context; elsewhere it is dropped'() {
    await inTempDir(async (dir) => {
      for (const event of ['UserPromptSubmit', 'SessionStart']) {
        const { out } = await run(dir, event, printing(dir, 'remember this\n'))
        assert.deepEqual(out, { hookSpecificOutput: { hookEventName: event, additionalContext: 'remember this' } }, event)
      }
      assert.deepEqual((await run(dir, 'UserPromptSubmit', printing(dir, ''))).out, {}, 'no text, no context')
      const { out, sent } = await run(dir, 'PostToolUse', printing(dir, 'just text'))
      assert.deepEqual(out, {})
      assert.deepEqual(sent, [])
    })
  },

  async 'exit 2 blocks the way the CLI does, per event'() {
    await inTempDir(async (dir) => {
      const nope = exiting(dir, 2, 'nope\n')
      const expected = {
        PreToolUse: { hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: 'nope' } },
        UserPromptSubmit: { decision: 'block', reason: 'nope' },
        Stop: { decision: 'block', reason: 'nope' },
        SubagentStop: { decision: 'block', reason: 'nope' },
        PostToolUse: { decision: 'block', reason: 'nope' },
        PostToolUseFailure: { decision: 'block', reason: 'nope' },
        PermissionRequest: { hookSpecificOutput: { hookEventName: 'PermissionRequest', decision: { behavior: 'deny', message: 'nope' } } },
      }
      for (const [event, result] of Object.entries(expected)) {
        const { out, sent } = await run(dir, event, nope)
        assert.deepEqual(out, result, event)
        assert.deepEqual(sent, [], event)
      }
      // An event with no blocking meaning: the CLI only shows stderr to the user.
      const { out, sent } = await run(dir, 'Notification', nope)
      assert.deepEqual(out, {})
      assert.equal(warnings(sent).length, 1)
      assert.match(warnings(sent)[0], /\(Notification\) exited with code 2/)
    })
  },

  async 'any other exit code is skipped with one warning'() {
    await inTempDir(async (dir) => {
      const command = exiting(dir, 1, 'boom')
      const { out, sent } = await run(dir, 'PreToolUse', command)
      assert.deepEqual(out, {})
      assert.deepEqual(warnings(sent), [`Your Claude Code hook "${shortCommand(command)}" (PreToolUse) exited with code 1; it was skipped.`])
    })
  },

  async 'a hook over its timeout is killed and skipped'() {
    await inTempDir(async (dir) => {
      const pidFile = join(dir, 'pid')
      const command = hookScript(dir, `writeFileSync(${JSON.stringify(pidFile)}, JSON.stringify([process.pid, process.ppid])); setTimeout(() => {}, 10000)`)
      const started = Date.now()
      const { out, sent } = await run(dir, 'PreToolUse', command, { timeoutS: 1 })
      assert.ok(Date.now() - started < 2000, `resolved after ${Date.now() - started} ms`)
      assert.deepEqual(out, {})
      assert.equal(warnings(sent).length, 1)
      assert.match(warnings(sent)[0], /\(PreToolUse\) timed out after 1 s; it was skipped\.$/)
      const [hook, shell] = JSON.parse(readFileSync(pidFile, 'utf8'))
      assert.ok(await goneWithin(hook, 1500), 'the hook still runs')
      // cmd.exe stays the hook's parent; a POSIX sh may exec the hook (its parent is then this process).
      if (shell !== process.pid) assert.ok(await goneWithin(shell, 1500), 'the hook\'s shell still runs')
    })
  },

  async 'an aborted turn kills the hook'() {
    await inTempDir(async (dir) => {
      const pidFile = join(dir, 'pid')
      const command = hookScript(dir, `writeFileSync(${JSON.stringify(pidFile)}, String(process.pid)); setTimeout(() => {}, 10000)`)
      const abort = new AbortController()
      const pending = run(dir, 'Stop', command, { signal: abort.signal })
      const pid = Number(await waitForFile(pidFile, 5000))
      abort.abort()
      const { out, sent } = await pending
      assert.deepEqual(out, {})
      assert.deepEqual(sent, [], 'an interrupted turn is no hook failure')
      assert.ok(await goneWithin(pid, 1500), 'the hook still runs')
      // Already aborted: nothing starts.
      const { out: again } = await run(dir, 'Stop', command, { signal: AbortSignal.abort() })
      assert.deepEqual(again, {})
    })
  },

  'a process tree lists children before their parent'() {
    const ps = ' 1 0\n 10   1\n 20 10\n 21 10\n 30 20\n 99 1\nbad line\n'
    assert.deepEqual(processTree(10, ps), [30, 20, 21, 10])
    assert.deepEqual(processTree(10, ''), [10], 'no ps: the hook alone')
  },

  // The broker stops a run by killing the sidecar's process group: a hook must
  // sit in it. A timeout, an abort or the sidecar's exit end the hook's children too.
  async 'a hook stays in the sidecar\'s process group, and its children die with it'() {
    if (process.platform === 'win32') {
      console.log('     skipped on Windows: no process groups; taskkill /T ends the tree')
      return
    }
    await inTempDir(async (dir) => {
      const pgid = (pid) => spawnSync('ps', ['-o', 'pgid=', '-p', String(pid)], { encoding: 'utf8' }).stdout.trim()
      const pids = []
      try {
        for (const how of ['timeout', 'abort']) {
          const pidFile = join(dir, `${how}.pids`)
          const abort = new AbortController()
          const pending = run(dir, 'PreToolUse', withChild(dir, pidFile), how === 'timeout' ? { timeoutS: 2 } : { signal: abort.signal })
          const [hook, child] = JSON.parse(await waitForFile(pidFile, 5000))
          pids.push(hook, child)
          assert.equal(pgid(hook), pgid(process.pid), `${how}: the hook left the sidecar's process group`)
          if (how === 'abort') abort.abort()
          await pending
          assert.ok(await goneWithin(hook, 1500), `${how}: the hook still runs`)
          assert.ok(await goneWithin(child, 1500), `${how}: the hook's child still runs`)
        }
        // The sidecar exits while a hook runs.
        const pidFile = join(dir, 'exit.pids')
        const code = `const { runCommandHook } = await import(${JSON.stringify(pathToFileURL(join(here, 'user-hooks.mjs')).href)})
const { existsSync } = await import('node:fs')
void runCommandHook({ event: 'Stop', command: process.argv[1], timeoutS: 60 }, {}, { cwd: process.argv[2], env: process.env, send: () => {} })
const wait = setInterval(() => { if (existsSync(process.argv[3])) { clearInterval(wait); process.exit(0) } }, 25)`
        const sidecar = spawnSync(process.execPath, ['--input-type=module', '-e', code, withChild(dir, pidFile), dir, pidFile], { encoding: 'utf8', timeout: 10000 })
        assert.equal(sidecar.status, 0, sidecar.stderr)
        const [hook, child] = JSON.parse(readFileSync(pidFile, 'utf8'))
        pids.push(hook, child)
        assert.ok(await goneWithin(hook, 1500), 'exit: the hook still runs')
        assert.ok(await goneWithin(child, 1500), 'exit: the hook\'s child still runs')
      } finally {
        for (const pid of pids) {
          try {
            process.kill(pid, 'SIGKILL')
          } catch {
            // Already gone, as it should be.
          }
        }
      }
    })
  },

  // `sleep &` outlives the shell and holds its stdout: the shell is reaped, so
  // its pid may be reused and must not be signalled; the run still settles. The
  // orphan sits in the sidecar's process group (the broker's group kill ends it).
  async 'a hook whose shell exited is not signalled, and its background child cannot keep it pending'() {
    if (process.platform === 'win32') {
      console.log('     skipped on Windows: no `&` orphan in a POSIX shell to reproduce')
      return
    }
    await inTempDir(async (dir) => {
      const pidFile = join(dir, 'bg.pid')
      const realKill = process.kill
      const signalled = []
      process.kill = (pid, signal) => {
        if (signal !== 0) signalled.push([pid, signal])
        return realKill.call(process, pid, signal)
      }
      try {
        const started = Date.now()
        const { out, sent } = await run(dir, 'Stop', `echo $$ > sh.pid; sleep 30 & echo $! > bg.pid; echo started`, { timeoutS: 1 })
        assert.ok(Date.now() - started < 2000, `resolved after ${Date.now() - started} ms`)
        assert.deepEqual(out, {})
        assert.equal(warnings(sent).length, 1)
        await sleep(1200) // past the kill grace
        const shell = Number(readFileSync(join(dir, 'sh.pid'), 'utf8'))
        assert.deepEqual(signalled.filter(([pid]) => pid === shell), [], 'the reaped shell\'s pid was signalled')
        // In a process of its own: with the pipes left open, `sleep 30` would hold its event loop.
        const sub = join(dir, 'sub')
        mkdirSync(sub)
        const code = `const { runCommandHook } = await import(${JSON.stringify(pathToFileURL(join(here, 'user-hooks.mjs')).href)})
await runCommandHook({ event: 'Stop', command: 'sleep 30 & echo $! > bg.pid; echo started', timeoutS: 1 }, {}, { cwd: process.argv[1], env: process.env, send: () => {} })`
        const drained = spawnSync(process.execPath, ['--input-type=module', '-e', code, sub], { encoding: 'utf8', timeout: 10000 })
        try {
          process.kill(Number(readFileSync(join(sub, 'bg.pid'), 'utf8')), 'SIGKILL')
        } catch {
          // No pid file or already gone.
        }
        assert.equal(drained.status, 0, `the background child kept the hook's process alive: ${drained.error?.code ?? drained.stderr}`)
      } finally {
        process.kill = realKill
        try {
          process.kill(Number(readFileSync(pidFile, 'utf8')), 'SIGKILL')
        } catch {
          // No pid file or already gone.
        }
      }
    })
  },

  async 'a hook that cannot start or prints broken JSON never fails the turn'() {
    await inTempDir(async (dir) => {
      let r = await run(dir, 'PreToolUse', 'no-such-command-for-puppeteer-hooks')
      assert.deepEqual(r.out, {})
      assert.equal(warnings(r.sent).length, 1)
      r = await run(dir, 'PreToolUse', printing(dir, 'x'), { cwd: join(dir, 'no-such-folder') })
      assert.deepEqual(r.out, {})
      assert.equal(warnings(r.sent).length, 1)
      assert.match(warnings(r.sent)[0], /could not start; it was skipped\.$/)
      r = await run(dir, 'PreToolUse', printing(dir, '{bad json'))
      assert.deepEqual(r.out, {})
      assert.match(warnings(r.sent)[0], /printed output that is not valid JSON; used as text\.$/)
      const out = await runCommandHook({ event: 'Stop', command: exiting(dir, 1), timeoutS: 60 }, {}, { cwd: dir, env: process.env, send: () => { throw new Error('closed') } })
      assert.deepEqual(out, {}, 'a send that throws is no failure either')
    })
  },

  async 'a warning names the hook by a short command, never its env, input or output'() {
    await inTempDir(async (dir) => {
      const script = hookScript(dir, `process.stdout.write('s3cr3t'); process.stderr.write('s3cr3t ' + process.env.SECRET_X); process.exitCode = 1`)
      const command = `TOKEN=tok3nvalue OTHER="a b" ${script} ${'x'.repeat(200)}`
      const { sent } = await run(dir, 'PreToolUse', command, { env: { ...process.env, SECRET_X: 's3cr3t' }, input: { prompt: 's3cr3t' } })
      const [text] = warnings(sent)
      assert.ok(text, 'warned')
      assert.ok(!text.includes('s3cr3t') && !text.includes('tok3nvalue') && !text.includes('a b'), text)
      const short = /hook "(.*)" \(/.exec(text)[1]
      assert.ok(short.length <= 80, `${short.length}: ${short}`)
      assert.ok(short.startsWith('TOKEN=… OTHER=… '), short)
      assert.equal(shortCommand('  a\n\tb  '), 'a b')
      assert.equal(shortCommand('x'.repeat(100)).length, 80)
    })
  },

  async 'a background hook (async) does not hold the turn'() {
    await inTempDir(async (dir) => {
      const marker = join(dir, 'marker')
      const command = hookScript(dir, `setTimeout(() => writeFileSync(${JSON.stringify(marker)}, 'done'), 500)`)
      writeJson(join(dir, 'settings.json'), commandHooks('Stop', command, { async: true }))
      const snapshot = loadUserHooks({ CLAUDE_CONFIG_DIR: dir })
      assert.equal(snapshot.hooks[0].background, true)
      const hooks = withUserHooks(undefined, snapshot, { cwd: dir, env: process.env, send: noSend })
      const started = Date.now()
      assert.deepEqual(await hooks.Stop[0].hooks[0]({ hook_event_name: 'Stop' }, undefined, { signal: new AbortController().signal }), {})
      assert.ok(Date.now() - started < 400, 'waited for the hook')
      assert.equal(await waitForFile(marker, 5000), 'done')
    })
  },

  // ---- applyRunSettings: merge and notice ---------------------------------

  'with the flag unset nothing of the user file is registered'() {
    return inTempDir((dir) => {
      const env = () => ({ CLAUDE_CONFIG_DIR: dir })
      const bare = { cwd: dir }
      applyRunSettings(bare, {}, noSend, env())
      writeJson(join(dir, 'settings.json'), commandHooks('PreToolUse', 'echo x'))
      const options = { cwd: dir }
      const sent = []
      applyRunSettings(options, {}, (m) => sent.push(m), env())
      assert.equal(options.hooks, undefined)
      assert.equal(options.settings.disableAllHooks, true)
      assert.deepEqual(options, bare)
      assert.deepEqual(sent.map((m) => m.text), [HOOKS_OFF_TEXT])
    })
  },

  'a side task registers no user hook'() {
    return inTempDir((dir) => {
      writeJson(join(dir, 'settings.json'), commandHooks('PreToolUse', 'echo x'))
      const env = { CLAUDE_CONFIG_DIR: dir, PUPPETEER_RUN_USER_HOOKS: '1' }
      const options = { cwd: dir }
      applyRunSettings(options, { noTools: true }, noSend, env, loadUserHooks(env))
      assert.deepEqual(options, { cwd: dir })
    })
  },

  'the user hooks come after every Puppeteer hook, which all stay'() {
    return inTempDir((dir) => {
      writeJson(join(dir, 'settings.json'), {
        hooks: Object.fromEntries(['PreToolUse', 'PostToolUse', 'Stop'].map((e) => [e, [{ hooks: [{ type: 'command', command: `echo ${e}` }] }]])),
      })
      const env = { CLAUDE_CONFIG_DIR: dir }
      const own = async () => ({})
      // What main.mjs puts in place before applyRunSettings: verify-on-stop,
      // the routing ceiling, large MCP results, then the MCP guard.
      const options = { cwd: dir, hooks: { PreToolUse: [{ hooks: [own] }], PostToolUse: [{ hooks: [own] }], Stop: [{ hooks: [own] }] } }
      options.hooks = withRoutingCeiling(options.hooks, () => 'claude-sonnet-4-5', noSend, undefined)
      options.hooks = withLargeMcpResults(options.hooks, { dir: join(dir, 'mcp-results'), maxChars: 100 })
      applyMcpLockdown(options, noSend, () => null)
      const before = Object.fromEntries(Object.entries(options.hooks).map(([e, list]) => [e, [...list]]))
      const sent = []
      applyRunSettings(options, {}, (m) => sent.push(m), env, loadUserHooks(env))
      assert.equal(options.settings.disableAllHooks, true)
      for (const [event, list] of Object.entries(before)) {
        const now = options.hooks[event]
        assert.deepEqual(now.slice(0, list.length), list, `${event}: Puppeteer's matchers kept, first`)
        assert.ok(list.every((m) => !userMatchers({ x: [m] }).length), `${event}: no user matcher before`)
        assert.equal(now.length - list.length, 1, event)
        assert.equal(userMatchers({ x: now.slice(list.length) }).length, 1, event)
      }
      assert.deepEqual(sent, [], 'every user hook runs: no notice')
    })
  },

  'with the flag set, a hook that still cannot run gets the partial notice'() {
    return inTempDir((dir) => {
      const config = join(dir, 'config')
      const env = { CLAUDE_CONFIG_DIR: config }
      const notices = (setup) => {
        rmSync(config, { recursive: true, force: true })
        rmSync(join(dir, '.claude'), { recursive: true, force: true })
        writeJson(join(config, 'settings.json'), commandHooks('Stop', 'echo ok'))
        setup()
        const sent = []
        applyRunSettings({ cwd: dir }, {}, (m) => sent.push(m), env, loadUserHooks(env))
        return sent.map((m) => [m.type, m.level, m.text])
      }
      const partial = [['_puppeteer_log', 'warn', HOOKS_PARTIAL_TEXT]]
      assert.deepEqual(notices(() => {}), [], 'only command hooks on known events')
      assert.deepEqual(notices(() => writeJson(join(dir, '.claude', 'settings.json'), commandHooks('Stop', 'echo p'))), partial, 'project file')
      assert.deepEqual(notices(() => writeJson(join(config, 'settings.json'), { hooks: { Stop: [{ hooks: [{ type: 'command', command: 'a' }, { type: 'mcp_tool', server: 's', tool: 't' }] }] } })), partial, 'not a command')
      assert.deepEqual(notices(() => writeJson(join(config, 'settings.json'), { hooks: { Stop: [{ hooks: [{ type: 'command', command: 'a' }] }], NotAnEvent: [{ hooks: [{ type: 'command', command: 'a' }] }] } })), partial, 'unknown event')
      assert.deepEqual(notices(() => writeJson(join(config, 'settings.json'), { ...commandHooks('Stop', 'a'), enabledPlugins: { 'p@m': true } })), partial, 'enabled plugin')
      assert.deepEqual(notices(() => writeJson(join(config, 'settings.json'), { hooks: { ...commandHooks('Stop', 'a').hooks, ...commandHooks('SessionStart', 'b').hooks } })), partial, 'SessionStart')
      assert.ok(HOOKS_PARTIAL_TEXT.startsWith('Some of your Claude Code hooks are off in this Puppeteer session:'))
      assert.match(HOOKS_PARTIAL_TEXT, /SessionStart and SessionEnd hooks are not run/)
      assert.deepEqual(notices(() => {
        mkdirSync(join(config, 'skills', 's'), { recursive: true })
        writeFileSync(join(config, 'skills', 's', 'SKILL.md'), '---\nhooks:\n  Stop: []\n---\n')
      }), partial, 'skill hooks')
      assert.deepEqual(notices(() => {
        mkdirSync(join(config, 'agents'), { recursive: true })
        writeFileSync(join(config, 'agents', 'a.md'), '---\nhooks:\n  Stop: []\n---\n')
      }), partial, 'agent hooks')
      assert.deepEqual(notices(() => writeJson(join(config, 'settings.json'), { disableAllHooks: true, ...commandHooks('Stop', 'a') })), [], 'the file turns its hooks off')
    })
  },

  // The flag is on but no hook of the user file is registered: "your command
  // hooks run" would claim a protection the user does not have.
  'with the flag set but no user hook registered, the full notice stays'() {
    return inTempDir((dir) => {
      const config = join(dir, 'config')
      const env = { CLAUDE_CONFIG_DIR: config }
      const notice = (settings) => {
        writeJson(join(config, 'settings.json'), settings)
        const sent = []
        applyRunSettings({ cwd: dir }, {}, (m) => sent.push(m), env, loadUserHooks(env))
        return sent.map((m) => [m.type, m.level, m.text])
      }
      const off = [['_puppeteer_log', 'warn', HOOKS_OFF_TEXT]]
      assert.deepEqual(notice({ allowManagedHooksOnly: true, ...commandHooks('PreToolUse', 'block-secrets.sh') }), off, 'allowManagedHooksOnly')
      assert.deepEqual(notice({ hooks: { Stop: [{ hooks: [{ type: 'mcp_tool', server: 's', tool: 't' }] }] } }), off, 'not a command only')
      assert.deepEqual(notice({ hooks: { NotAnEvent: [{ hooks: [{ type: 'command', command: 'a' }] }] } }), off, 'unknown event only')
      assert.deepEqual(notice(commandHooks('SessionEnd', 'a')), off, 'SessionEnd only')
    })
  },
}

let failed = 0
for (const [name, fn] of Object.entries(tests)) {
  try {
    await fn()
    console.log(`ok   ${name}`)
  } catch (e) {
    failed++
    console.log(`FAIL ${name}\n     ${e.message}`)
  }
}
console.log(failed ? `\n${failed} failed` : `\nall ${Object.keys(tests).length} passed`)
process.exit(failed ? 1 : 0)
