// Tests for the gh/glab/aws/az/terraform shim: its request, its exit codes, and
// the shim end to end against a fake broker speaking the relay protocol.
// Run with: node --test sidecar-proxy/shim.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import fs from 'node:fs'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { pathWithoutDir, resolveReal, azureMfaRequired, gitAccountSelector, cloudAccountSelector, stripAwsProfileArgs, buildExecRequest, exitCodeFor, brokerUnreachableMessage, AZURE_MFA_HINT } from './shim.mjs'
import { FRAME, encodeFrame, encodeData } from './relay.mjs'

test('pathWithoutDir removes only the given dir', () => {
  assert.equal(pathWithoutDir('/shim:/usr/bin:/shim/:/bin', '/shim', 'linux'), '/usr/bin:/bin')
  // Windows: `;`, any case, quoted entries.
  assert.equal(
    pathWithoutDir('C:\\App\\shim;"C:\\Program Files\\GitHub CLI";c:\\app\\SHIM\\;C:\\bin', 'C:\\App\\shim', 'win32'),
    'C:\\Program Files\\GitHub CLI;C:\\bin',
  )
})

test('azureMfaRequired spots Entra / ARM MFA rejections only', () => {
  assert.ok(azureMfaRequired('ERROR: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication'))
  assert.ok(azureMfaRequired('AADSTS50079: The user is required to use multi-factor authentication.'))
  assert.ok(azureMfaRequired("ERROR: (RequestDisallowedByAzure) Resource 'vm' was disallowed by Azure: ... without authenticating through MFA."))
  assert.ok(!azureMfaRequired('ERROR: (RequestDisallowedByAzure) Resource was disallowed by policy.'))
  assert.ok(!azureMfaRequired('AADSTS700082: The refresh token has expired due to inactivity.'))
  assert.ok(!azureMfaRequired('ERROR: (ResourceNotFound) not found'))
})

test('gitAccountSelector: trimmed PUPPETEER_GIT_ACCOUNT, blank/unset → default', () => {
  assert.equal(gitAccountSelector({ PUPPETEER_GIT_ACCOUNT: ' work ' }), 'work')
  assert.equal(gitAccountSelector({ PUPPETEER_GIT_ACCOUNT: '  ' }), null)
  assert.equal(gitAccountSelector({}), null)
})

test('cloudAccountSelector: trimmed PUPPETEER_AWS_ACCOUNT / PUPPETEER_AZURE_ACCOUNT, blank/unset → default', () => {
  assert.equal(cloudAccountSelector({ PUPPETEER_AWS_ACCOUNT: ' prod ' }, 'PUPPETEER_AWS_ACCOUNT'), 'prod')
  assert.equal(cloudAccountSelector({ PUPPETEER_AWS_ACCOUNT: 'prod' }, 'PUPPETEER_AZURE_ACCOUNT'), null)
  assert.equal(cloudAccountSelector({ PUPPETEER_AZURE_ACCOUNT: ' ' }, 'PUPPETEER_AZURE_ACCOUNT'), null)
})

test('stripAwsProfileArgs: drops --profile and reports its value', () => {
  assert.deepEqual(stripAwsProfileArgs(['s3', 'ls', '--profile', 'prod']), { argv: ['s3', 'ls'], stripped: true, profile: 'prod' })
  assert.deepEqual(stripAwsProfileArgs(['--profile=dev', 'sts', 'get-caller-identity']), { argv: ['sts', 'get-caller-identity'], stripped: true, profile: 'dev' })
  assert.deepEqual(stripAwsProfileArgs(['s3', 'ls']), { argv: ['s3', 'ls'], stripped: false, profile: null })
})

test('resolveReal skips the shim dir and, on Windows, follows PATHEXT', () => {
  const on = (...files) => (c) => files.includes(c)
  assert.equal(
    resolveReal('gh', { pathValue: '/shim:/usr/bin:/opt/bin', dir: '/shim', platform: 'darwin', runnable: on('/shim/gh', '/opt/bin/gh') }),
    '/opt/bin/gh',
  )
  const win = { pathValue: 'C:\\shim;C:\\Windows;C:\\gh', dir: 'C:\\shim', platform: 'win32', pathext: '.COM;.EXE;.BAT;.CMD' }
  // The shim's own gh.cmd and the extensionless script are never picked.
  assert.equal(resolveReal('gh', { ...win, runnable: on('C:\\shim\\gh.cmd', 'C:\\shim\\gh', 'C:\\gh\\gh.exe') }), 'C:\\gh\\gh.exe')
  assert.equal(resolveReal('gh', { ...win, runnable: on('C:\\gh\\gh') }), null)
  // First match in PATHEXT order within a dir, first dir wins — as cmd does.
  assert.equal(resolveReal('az', { ...win, runnable: on('C:\\Windows\\az.cmd', 'C:\\gh\\az.exe') }), 'C:\\Windows\\az.cmd')
})

test('every PATH shim has a Windows .cmd wrapper that runs it with node', () => {
  const dir = path.dirname(fileURLToPath(import.meta.url))
  for (const tool of ['gh', 'glab', 'aws', 'az', 'terraform', 'ssh', 'scp']) {
    assert.ok(fs.readFileSync(path.join(dir, tool), 'utf8').startsWith('#!/usr/bin/env node'), tool)
    assert.match(fs.readFileSync(path.join(dir, `${tool}.cmd`), 'utf8'), new RegExp(`^@node "%~dp0${tool}" %\\*\\r?$`, 'm'), tool)
  }
})

test('the askpass helper has a Windows .cmd wrapper that runs it with node (AU-30)', () => {
  const dir = path.dirname(fileURLToPath(import.meta.url))
  assert.ok(fs.readFileSync(path.join(dir, 'puppeteer-askpass'), 'utf8').startsWith('#!/usr/bin/env node'))
  const cmd = fs.readFileSync(path.join(dir, 'puppeteer-askpass.cmd'), 'utf8')
  assert.match(cmd, /^@node "%~dp0puppeteer-askpass" %\*\r?$/m)
  // Only the prompt is forwarded; the passphrase stays in the environment.
  assert.doesNotMatch(cmd, /PUPPETEER_ASKPASS_PASS/)
})

test('buildExecRequest: op exec, cwd, the caller env, selectors; no host claim', () => {
  const env = { PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1', PUPPETEER_GIT_ACCOUNT: ' work ', PATH: '/usr/bin', NO_COLOR: '1' }
  const { req } = buildExecRequest('glab', ['mr', 'list', '-R', 'https://git.corp.io/g/r'], env, '/repo')
  assert.deepEqual(req, {
    op: 'exec',
    project_id: 'p1',
    run_id: 'r1',
    tool: 'glab',
    argv: ['mr', 'list', '-R', 'https://git.corp.io/g/r'],
    cwd: '/repo',
    env,
    account: 'work',
  })
  // The glab host is picked by the app now.
  assert.equal(req.host, undefined)
  const az = buildExecRequest('az', ['group', 'list'], { PUPPETEER_AZURE_ACCOUNT: 'prod' }, '/x').req
  assert.equal(az.azure_account, 'prod')
  assert.equal(az.account, undefined)
})

// The run's broker secret proves the request comes from that run.
test('buildExecRequest: carries the run secret only when the env has one', () => {
  const env = { PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1', PUPPETEER_BROKER_AUTH: 'sec-1' }
  assert.equal(buildExecRequest('gh', ['pr', 'list'], env, '/repo').req.run_secret, 'sec-1')
  const none = buildExecRequest('gh', ['pr', 'list'], { PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1' }, '/repo').req
  assert.equal('run_secret' in none, false)
})

// The broker must judge the very argv the real `aws` runs: a `--profile` value
// left in the request reads as a positional (`ec2 <describe-instances>`), so a
// read-only op name could stand in for the destructive one that actually runs.
test('buildExecRequest: aws --profile goes only in aws_profile', () => {
  for (const [argv, profile] of [
    [['ec2', '--profile', 'describe-instances', 'terminate-instances', '--instance-ids', 'i-1'], 'describe-instances'],
    [['s3', '--profile=prod', 'rm', 's3://bucket', '--recursive'], 'prod'],
  ]) {
    const { req, profileStripped } = buildExecRequest('aws', argv, { PUPPETEER_AWS_ACCOUNT: '' }, '/x')
    assert.ok(profileStripped)
    assert.ok(!req.argv.some((a) => a.startsWith('--profile') || a === profile), JSON.stringify(req.argv))
    assert.equal(req.aws_profile, profile)
    assert.equal(req.aws_account, null)
  }
})

test('buildExecRequest: terraform claims nothing about its config (the app scans it)', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-shim-'))
  try {
    fs.writeFileSync(path.join(dir, 'main.tf'), 'data "external" "x" {\n  program = ["sh", "x.sh"]\n}\n')
    const { req } = buildExecRequest('terraform', ['plan'], {}, dir)
    assert.equal('tf_external_code' in req, false)
    assert.equal('tf_external_hits' in req, false)
    assert.equal(req.cwd, dir)
  } finally {
    fs.rmSync(dir, { recursive: true, force: true })
  }
})

test('exitCodeFor: deny 99, not found 96, batch 99, exec failure 95, child code / signal', () => {
  const said = []
  const say = (m) => said.push(m)
  assert.equal(exitCodeFor('gh', { decision: 'deny', reason: 'nope' }, say), 99)
  assert.equal(exitCodeFor('gh', { decision: 'allow', failure: 'not_found' }, say), 96)
  assert.equal(exitCodeFor('gh', { decision: 'allow', failure: 'batch_refused' }, say), 99)
  assert.equal(exitCodeFor('gh', { decision: 'allow', failure: 'exec_failed' }, say), 95)
  assert.equal(exitCodeFor('gh', { decision: 'allow', exit: { code: 3, signal: null } }, say), 3)
  // A signal reads as a shell reports it: 128 + n, for a name or the app's `SIG<n>`.
  assert.equal(exitCodeFor('gh', { decision: 'allow', exit: { code: null, signal: 'SIGTERM' } }, say), 143)
  assert.equal(exitCodeFor('gh', { decision: 'allow', exit: { code: null, signal: 'SIG11' } }, say), 139)
  assert.equal(exitCodeFor('az', { decision: 'allow', exit: { code: 1, signal: null } }, say, true), 1)
  assert.deepEqual(said.slice(0, 2), ['puppeteer: gh — nope\n', "puppeteer: real gh not found on the app's PATH (install it to use this run)\n"])
  assert.equal(said.at(-1), AZURE_MFA_HINT)
})

test('brokerUnreachableMessage: a sandbox-blocked socket says so, anything else stays generic', () => {
  for (const code of ['EPERM', 'EACCES']) {
    const msg = brokerUnreachableMessage('gh', { code })
    assert.equal(
      msg,
      'puppeteer: gh — the command sandbox blocks the Puppeteer credential broker (fail-closed). ' +
        'In Codex, allow network access for this project (sandbox_workspace_write.network_access) or use Bypass.\n',
    )
    assert.match(brokerUnreachableMessage('gh', { code }, 'puppeteer_github_2'), /Use the Puppeteer GitHub tool \(puppeteer_github_2 \/ gh\)/)
  }
  for (const err of [{ code: 'ENOENT' }, { code: 'ECONNREFUSED' }, new Error('broker closed connection'), undefined]) {
    assert.equal(brokerUnreachableMessage('aws', err), 'puppeteer: broker unreachable — aws denied (fail-closed)\n')
  }
})

/**
 * A fake broker: records each request and answers with `decision`, then
 * (after allow) the given frames.
 */
async function fakeBroker(decision, frames = []) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-shim-'))
  const endpoint = process.platform === 'win32' ? `\\\\.\\pipe\\${path.basename(dir)}` : path.join(dir, 'b.sock')
  const seen = { requests: [], stdin: Buffer.alloc(0) }
  const server = net.createServer((c) => {
    let buf = Buffer.alloc(0)
    let answered = false
    let finished = false
    // Like the app, the child's output follows the client's stdin EOF here.
    const finish = () => {
      if (finished || !buf.includes(Buffer.from([FRAME.STDIN_EOF, 0, 0, 0, 0]))) return
      finished = true
      seen.stdin = buf
      for (const f of frames) c.write(f)
      c.end()
    }
    c.on('data', (d) => {
      buf = Buffer.concat([buf, d])
      if (answered) return finish()
      const nl = buf.indexOf(0x0a)
      if (nl < 0) return
      seen.requests.push(JSON.parse(buf.subarray(0, nl).toString('utf8')))
      buf = buf.subarray(nl + 1)
      answered = true
      c.write(JSON.stringify(decision) + '\n')
      if (decision.decision !== 'allow') return c.end()
      finish()
    })
    c.on('error', () => {})
  })
  await new Promise((r) => server.listen(endpoint, r))
  return {
    endpoint,
    seen,
    close: async () => {
      await new Promise((r) => server.close(r))
      fs.rmSync(dir, { recursive: true, force: true })
    },
  }
}

async function runShim(tool, argv, endpoint, extraEnv = {}) {
  const shim = path.join(path.dirname(fileURLToPath(import.meta.url)), tool)
  const child = spawn(process.execPath, [shim, ...argv], {
    env: { ...process.env, PUPPETEER_BROKER_SOCK: endpoint, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1', ...extraEnv },
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  let out = ''
  let err = ''
  child.stdout.on('data', (d) => { out += d })
  child.stderr.on('data', (d) => { err += d })
  const code = await new Promise((r) => child.on('close', r))
  return { code, out, err }
}

test('shim end to end: relayed output and exit code, the request carries no credential', async () => {
  const broker = await fakeBroker({ decision: 'allow' }, [
    encodeFrame(FRAME.STDOUT, 'hello from gh\n'),
    encodeFrame(FRAME.STDERR, 'a warning\n'),
    encodeFrame(FRAME.EXIT, JSON.stringify({ code: 4, signal: null })),
  ])
  try {
    const r = await runShim('gh', ['pr', 'list'], broker.endpoint, { PUPPETEER_GIT_ACCOUNT: 'work' })
    assert.equal(r.code, 4)
    assert.equal(r.out, 'hello from gh\n')
    assert.equal(r.err, 'a warning\n')
    const req = broker.seen.requests[0]
    assert.equal(req.op, 'exec')
    assert.deepEqual(req.argv, ['pr', 'list'])
    assert.equal(req.account, 'work')
    assert.equal(req.cwd, process.cwd())
    // stdin was /dev/null: the app gets an immediate stdin EOF frame.
    assert.deepEqual([...broker.seen.stdin], [FRAME.STDIN_EOF, 0, 0, 0, 0])
  } finally {
    await broker.close()
  }
})

test('shim end to end: deny, not found, aws --profile notice, az MFA hint', async () => {
  let broker = await fakeBroker({ decision: 'deny', reason: 'gh auth token is never allowed' })
  try {
    const r = await runShim('gh', ['auth', 'token'], broker.endpoint)
    assert.equal(r.code, 99)
    assert.equal(r.err, 'puppeteer: gh — gh auth token is never allowed\n')
  } finally {
    await broker.close()
  }
  broker = await fakeBroker({ decision: 'allow' }, [encodeFrame(FRAME.SPAWN_FAILED, 'not_found')])
  try {
    const r = await runShim('glab', ['mr', 'list'], broker.endpoint)
    assert.equal(r.code, 96)
  } finally {
    await broker.close()
  }
  broker = await fakeBroker({ decision: 'allow', aws_account_label: 'prod' }, [encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}')])
  try {
    const r = await runShim('aws', ['s3', 'ls', '--profile', 'prod'], broker.endpoint)
    assert.equal(r.code, 0)
    assert.match(r.err, /using the project's AWS account "prod"/)
    assert.equal(broker.seen.requests[0].aws_profile, 'prod')
  } finally {
    await broker.close()
  }
  broker = await fakeBroker({ decision: 'allow', azure: true }, [
    encodeFrame(FRAME.STDERR, 'ERROR: AADSTS500'),
    encodeFrame(FRAME.STDERR, '76: you must use multi-factor authentication\n'),
    encodeFrame(FRAME.EXIT, '{"code":1,"signal":null}'),
  ])
  try {
    const r = await runShim('az', ['vm', 'create'], broker.endpoint)
    assert.equal(r.code, 1)
    assert.ok(r.err.endsWith(AZURE_MFA_HINT), r.err)
  } finally {
    await broker.close()
  }
})

test('shim: no broker → 98, not configured → 97', async () => {
  const missing = process.platform === 'win32' ? '\\\\.\\pipe\\puppeteer-no-such-pipe' : path.join(os.tmpdir(), 'puppeteer-no-such.sock')
  const r = await runShim('gh', ['pr', 'list'], missing)
  assert.equal(r.code, 98)
  assert.equal(r.err, 'puppeteer: broker unreachable — gh denied (fail-closed)\n')
  assert.equal((await runShim('gh', ['pr', 'list'], '')).code, 97)
})

// A socket the shim may not reach (EACCES), as under a sandbox that blocks it.
test('shim: a broker the sandbox blocks → 98 with the sandbox hint, nothing relayed', { skip: process.platform === 'win32' || process.getuid?.() === 0 }, async () => {
  const broker = await fakeBroker({ decision: 'allow' }, [encodeFrame(FRAME.EXIT, '{"code":0,"signal":null}')])
  const dir = path.dirname(broker.endpoint)
  fs.chmodSync(dir, 0o000)
  try {
    const r = await runShim('gh', ['pr', 'list'], broker.endpoint)
    assert.equal(r.code, 98)
    assert.equal(r.out, '')
    assert.match(r.err, /sandbox blocks/)
    assert.equal(broker.seen.requests.length, 0)
  } finally {
    fs.chmodSync(dir, 0o700)
    await broker.close()
  }
})

/**
 * Runs a shim and reads `which` ('stdout' | 'stderr') slowly, as Buffers: one
 * chunk, then a 2 ms pause, so the shim still holds output when EXIT arrives.
 * Resolves after both the stream's end and the child's close.
 */
async function runShimSlow(tool, argv, endpoint, which) {
  const shim = path.join(path.dirname(fileURLToPath(import.meta.url)), tool)
  const child = spawn(process.execPath, [shim, ...argv], {
    env: { ...process.env, PUPPETEER_BROKER_SOCK: endpoint, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1' },
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  const target = child[which]
  ;(which === 'stdout' ? child.stderr : child.stdout).resume()
  const chunks = []
  target.on('data', (d) => {
    chunks.push(d)
    target.pause()
    setTimeout(() => target.resume(), 2)
  })
  const ended = new Promise((r) => target.on('end', r))
  const code = await new Promise((r) => child.on('close', r))
  await ended
  return { code, got: Buffer.concat(chunks) }
}

const BIG = Buffer.alloc(20 * 2 ** 20, 0).map((_, i) => i % 251)

for (const [which, type] of [['stdout', FRAME.STDOUT], ['stderr', FRAME.STDERR]]) {
  test(`shim end to end: 20 MiB on ${which} reach a slow reader byte for byte before the exit`, { timeout: 60_000 }, async () => {
    const broker = await fakeBroker({ decision: 'allow' }, [
      ...encodeData(type, BIG),
      encodeFrame(FRAME.EXIT, JSON.stringify({ code: 7, signal: null })),
    ])
    try {
      const r = await runShimSlow('gh', ['api', '--paginate', 'repos'], broker.endpoint, which)
      assert.equal(r.code, 7)
      assert.equal(r.got.length, BIG.length)
      assert.ok(r.got.equals(BIG), 'payload differs')
    } finally {
      await broker.close()
    }
  })
}

test('shim end to end: the stdout reader going away ends the shim, no hang', { timeout: 60_000 }, async () => {
  const broker = await fakeBroker({ decision: 'allow' }, [
    ...encodeData(FRAME.STDOUT, BIG),
    encodeFrame(FRAME.EXIT, JSON.stringify({ code: 7, signal: null })),
  ])
  try {
    const shim = path.join(path.dirname(fileURLToPath(import.meta.url)), 'gh')
    const child = spawn(process.execPath, [shim, 'api'], {
      env: { ...process.env, PUPPETEER_BROKER_SOCK: broker.endpoint, PUPPETEER_PROJECT_ID: 'p1', PUPPETEER_RUN_ID: 'r1' },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    child.stderr.resume()
    child.stdout.once('data', () => child.stdout.destroy())
    const code = await new Promise((r) => child.on('close', r))
    // Node's unhandled EPIPE while relaying (today's behaviour, kept).
    assert.equal(code, 1)
  } finally {
    await broker.close()
  }
})
