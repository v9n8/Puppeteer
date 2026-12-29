#!/usr/bin/env node
// Deterministic tests of what user-hooks.mjs makes of a hook's command and
// output: the short command a warning names the hook by keeps no secret, and
// exit-0 output that starts with `{` but is not JSON is read as plain text.
// The hooks are real child processes (node scripts in a temp folder), as in
// test-user-hooks.mjs.
//
// Run: node test-user-hooks-output.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import assert from 'node:assert/strict'
import { runCommandHook, shortCommand } from './user-hooks.mjs'

// Forward slashes: the same command runs in /bin/sh, cmd.exe and Git Bash.
const fwd = (path) => path.replaceAll('\\', '/')
const NODE = fwd(process.execPath)

async function inTempDir(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'user-hooks-output-'))
  try {
    return await fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  }
}

// A hook that reads its input and prints `text`.
let scripts = 0
function printing(dir, text) {
  const file = join(dir, `hook-${++scripts}.mjs`)
  writeFileSync(file, `process.stdin.resume(); process.stdin.on('end', () => process.stdout.write(${JSON.stringify(text)}))\n`)
  return `"${NODE}" "${fwd(file)}"`
}

async function run(dir, event, command) {
  const sent = []
  const out = await runCommandHook({ event, command, timeoutS: 60 }, { hook_event_name: event }, { cwd: dir, env: process.env, send: (m) => sent.push(m) })
  return { out, warnings: sent.filter((m) => m.type === '_puppeteer_log' && m.level === 'warn').map((m) => m.text) }
}

const OPAQUE = 'ghp_A1b2C3d4E5f6G7h8I9j0K1l2M3n4'

const tests = {
  'a secret anywhere in the command is hidden'() {
    for (const [command, short] of [
      ['TOKEN=abc OTHER="a b" ./hook.sh', 'TOKEN=… OTHER=… ./hook.sh'],
      ['./hook.sh --fast API_KEY=abc DEBUG=\'x y\'', './hook.sh --fast API_KEY=… DEBUG=…'],
      ['cd /x && export SECRET=abc; run', 'cd /x && export SECRET=…; run'],
      ['curl https://h/x?api_key=abc&page=2', 'curl https://h/x?api_key=…&page=…'],
      ['curl --token=abc https://h', 'curl --token=… https://h'],
      ['curl --token abc https://h', 'curl --token … https://h'],
      ['tool --api-key abc --password=p1 --auth-token "a b" -v', 'tool --api-key … --password=… --auth-token … -v'],
      ['tool --session-cookie c --db-passwd p --client-secret s', 'tool --session-cookie … --db-passwd … --client-secret …'],
      ['tool --auth --verbose', 'tool --auth --verbose'],
      ['curl -H "Authorization: Bearer abc.def" https://h', 'curl -H "Authorization: Bearer …" https://h'],
      ["curl -H 'authorization: token abc' https://h", "curl -H 'authorization: token …' https://h"],
      ['curl -H "X-Api-Key: abc" -H "Cookie: s=1" https://h', 'curl -H "X-Api-Key: …" -H "Cookie: …" https://h'],
      ['http https://h "Bearer abc"', 'http https://h "Bearer …"'],
      ['wget --header="Basic dXNlcjpwYXNz" https://h', 'wget --header="Basic …" https://h'],
      ['git clone https://user:pass@github.com/a/b.git', 'git clone https://…@github.com/a/b.git'],
      [`echo ${OPAQUE}`, 'echo …'],
      ['run sk-ant-api03-abcdefghij0123456789xyz', 'run …'],
    ]) assert.equal(shortCommand(command), short, command)
  },

  'a secret inside quotes, a substitution, basic auth or a JSON body is hidden'() {
    for (const [command, short] of [
      ['bash -c "GH_TOKEN=hunter2 gh pr list"', 'bash -c "GH_TOKEN=… gh pr list"'],
      ["sh -c 'API_KEY=hunter2 ./notify.sh'", "sh -c 'API_KEY=… ./notify.sh'"],
      ['echo `TOKEN=hunter2 run`', 'echo `TOKEN=… run`'],
      ['FOO=$(printf hunter2) ./x', 'FOO=… ./x'],
      ['TOKEN=`cat ~/.tok` ./x', 'TOKEN=… ./x'],
      ['tool --token=$(cat ~/.tok) next', 'tool --token=… next'],
      ['tool --api-key `pass show k` next', 'tool --api-key … next'],
      ['curl -u user:hunter2 https://h', 'curl -u user:… https://h'],
      ['curl --user user:hunter2 https://h', 'curl --user user:… https://h'],
      ["curl --user='bob:hunter2' -U proxy:hunter3 https://h", "curl --user='bob:…' -U proxy:… https://h"],
      [`curl -d '{"token":"hunter2"}' https://x`, `curl -d '{"token":"…"}' https://x`],
      [`curl -d '{"password": "hunter 2", "page": 1}' https://x`, `curl -d '{"password": "…", "page": 1}' https://x`],
    ]) assert.equal(shortCommand(command), short, command)
  },

  'masking a long command takes linear time'() {
    const N = 100 * 1024
    const fill = (unit) => unit.repeat(Math.ceil(N / unit.length)).slice(0, N)
    // Each shape took seconds while a name part was unbounded; linear is a few
    // ms, so the bound leaves room for a slow CI machine.
    for (const command of ['x-' + fill('auth-'), '--' + fill('token'), fill('x-key-'), fill('a.'), fill(' a=b'), fill(' A=$('), fill('"key"')]) {
      const start = performance.now()
      shortCommand(command)
      const ms = performance.now() - start
      assert.ok(ms < 250, `${command.slice(0, 12)}…: ${ms.toFixed(0)} ms`)
    }
  },

  'a plain command stays as it is'() {
    for (const command of [
      'node ~/.claude/hooks/check-format.mjs --fix src/lib',
      'mysql -p hunter2 db',
      'npx prettier --check .',
      '/bin/echo a-long-plain-word-with-no-digits-at-all',
      'python3 -m hooks.guard --mode strict 2>/dev/null || true',
    ]) assert.equal(shortCommand(command), command, command)
  },

  'the secret is hidden before the command is cut to 80 characters'() {
    const command = `echo ${'a '.repeat(30)}--token=${'Zq9'.repeat(10)} tail`
    const short = shortCommand(command)
    assert.ok(!short.includes('Zq9'), short)
    assert.ok(short.length <= 80, short)
    assert.ok(!shortCommand(`echo ${'b '.repeat(35)}${OPAQUE}`).includes('ghp_'))
    assert.equal(shortCommand('  a\n\tb  '), 'a b')
    assert.equal(shortCommand('x'.repeat(100)).length, 80)
  },

  async 'output that starts with { but is not JSON is used as text, with one warning'() {
    await inTempDir(async (dir) => {
      for (const event of ['UserPromptSubmit', 'SessionStart']) {
        const { out, warnings } = await run(dir, event, printing(dir, '{not json} but notes\n'))
        assert.deepEqual(out, { hookSpecificOutput: { hookEventName: event, additionalContext: '{not json} but notes' } }, event)
        assert.equal(warnings.length, 1, event)
        assert.match(warnings[0], new RegExp(`\\(${event}\\) printed output that is not valid JSON; used as text\\.$`))
      }
      const { out, warnings } = await run(dir, 'PreToolUse', printing(dir, '{bad json'))
      assert.deepEqual(out, {}, 'other events ignore plain text, as before')
      assert.equal(warnings.length, 1)
      assert.match(warnings[0], /printed output that is not valid JSON; used as text\.$/)
    })
  },

  async 'valid JSON output and plain text are read as before'() {
    await inTempDir(async (dir) => {
      let r = await run(dir, 'Stop', printing(dir, JSON.stringify({ decision: 'block', reason: 'r', extra: 1 })))
      assert.deepEqual(r.out, { decision: 'block', reason: 'r' })
      assert.deepEqual(r.warnings, [])
      const own = { hookSpecificOutput: { hookEventName: 'UserPromptSubmit', additionalContext: 'from json' } }
      r = await run(dir, 'UserPromptSubmit', printing(dir, JSON.stringify(own)))
      assert.deepEqual(r.out, own)
      assert.deepEqual(r.warnings, [])
      r = await run(dir, 'SessionStart', printing(dir, 'plain notes'))
      assert.deepEqual(r.out, { hookSpecificOutput: { hookEventName: 'SessionStart', additionalContext: 'plain notes' } })
      assert.deepEqual(r.warnings, [])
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
