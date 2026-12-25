#!/usr/bin/env node
// The `git` tool of the puppeteer_github MCP server (github-broker-git.mjs):
// fetch / ls-remote / pull / push / remote show run outside Codex's sandbox
// with the run's git env, forwarded to the server by name only. git reaches
// nothing but Puppeteer's git proxy (here a fake one over `git http-backend`),
// no repo hook runs (with DV-44's guard on, only its AI-trace check does), git
// never goes into a submodule, and options that would change the program,
// repo or config git uses are refused.
//
// Pure cases, then the real github-broker-mcp.mjs over stdio with the env
// Codex gives a stdio server. Needs git on PATH.
//
// Run: node test-github-git.mjs   (from the sidecar-codex/ dir)

import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { delimiter, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { runCases } from '../sidecar/test-fixtures/real-cli-harness.mjs'
import { brokerEnv, githubBrokerConfig } from './github-broker-config.mjs'
import { checkGitArgv, cleanGitOutput, gitBinary, gitChildEnv, gitEnvNames, runGit } from './github-broker-git.mjs'
import { addGithubMcp } from './mcp-config.mjs'
import { localGit, runGitEnv, seedRepos, startGitProxy } from './test-fixture-git-proxy.mjs'

const SHIM_DIR = fileURLToPath(new URL('../sidecar-proxy', import.meta.url))
const TOKEN = 'fake-proxy-cred-cx03'
const BROKER_SECRET = 'fake-broker-secret-cx03'
const NOT_RUN = /is not run by this tool\. It runs only git commands that need the network/
const OPTION = /is not allowed in this tool/
const SUBMODULES = /does not go into submodules/
const UNROUTED = /reaches only remotes routed through Puppeteer's git proxy/
const WIN_NAMES = ['SystemRoot', 'USERPROFILE', 'HOMEDRIVE', 'HOMEPATH', 'TEMP', 'TMP', 'PATHEXT', 'ComSpec']
const ADDED = ['GIT_LFS_SKIP_SMUDGE', 'GIT_MERGE_AUTOEDIT', 'PUPPETEER_GIT_ACCOUNT', 'PUPPETEER_GIT_HOOKS_OWN_ONLY']
const TRAILER = 'Co-Authored-By: Claude <noreply@anthropic.com>'

const refused = (argv, re = OPTION) => assert.match(checkGitArgv(argv) ?? 'allowed', re, JSON.stringify(argv))
const allowed = (argv) => assert.equal(checkGitArgv(argv), null, JSON.stringify(argv))
const slash = (p) => p.replace(/\\/g, '/')

const pureCases = {
  'only the commands that need the network run'() {
    for (const argv of [['status'], ['commit', '-m', 'x'], ['remote', 'add', 'a', 'b'], ['remote'], ['FETCH'], ['clone', 'x']]) refused(argv, NOT_RUN)
    for (const argv of [[], 'fetch', [1], ['fetch', 'a\0b'], null]) refused(argv, /Pass git arguments as an array of strings/)
    for (const argv of [['remote', 'show', '-n', 'origin'], ['remote', 'show', 'origin'], ['ls-remote', 'origin', 'refs/pull/1/head'],
      ['push', '-u', 'origin', 'HEAD'], ['fetch', 'origin', 'pull/7/head:refs/remotes/origin/pr/7'], ['pull', '--ff-only']]) allowed(argv)
  },
  'every option that could change the program, repo or config git uses is refused'() {
    // Global options of git, under every command.
    for (const cmd of ['fetch', 'ls-remote', 'pull', 'push']) {
      for (const opt of ['-c', '-cx=y', '-qc', '-C', '-Cdir', '--config-env=a=b', '--exec-path=/x', '--git-dir=/x', '--git-d=/x',
        '--work-tree=/x', '--namespace=x', '--super-prefix=x', '--list-cmds=x', '--bare']) refused([cmd, opt, 'x'])
      refused([cmd, '--', '--git-dir=/x'])
    }
    for (const opt of ['--upload-pack', '--upload-pack=x', '--upload-pa=x', '--update-head-ok', '--update-h', '--submodule-prefix=x',
      '--recurse-submodules-default=yes', '-u', '-qu', '--recurse']) refused(['fetch', opt, 'origin'])
    refused(['fetch', '-u', 'origin', 'main:main'])
    // git would run inside each submodule, whose git dir a working-tree file picks.
    for (const cmd of ['fetch', 'pull', 'push']) {
      for (const opt of ['--recurse-submodules', '--recurse-submodules=yes', '--recurse-submodules=on-demand']) refused([cmd, opt, 'origin'], SUBMODULES)
      allowed([cmd, '--no-recurse-submodules', 'origin'])
    }
    refused(['fetch', 'origin', '--', '--upload-pack=x'])
    for (const opt of ['--upload-pack=x', '--upl=x', '--exec=x', '--ex=x', '-u', '-ux', '-qu']) refused(['ls-remote', opt, 'origin'])
    for (const opt of ['--upload-pack=x', '--strategy=x', '--strat=x', '-s', '-sours', '-qs', '--edit', '--ed', '-e', '-qe',
      '--rebase=interactive', '--rebase=i', '--reb=i', '-ri', '-qri']) refused(['pull', opt, 'origin'])
    for (const opt of ['--receive-pack=x', '--rece=x', '--exec=x', '--exe=x']) refused(['push', opt, 'origin'])
    for (const opt of ['-v', '--verbose', '--upload-pack=x', '--', '-nx']) refused(['remote', 'show', opt, 'origin'])
    // Safe: the value-taking letter ends the scan, and the rest is the value.
    for (const argv of [['pull', '-Xours'], ['pull', '-Xc'], ['pull', '--rebase'], ['pull', '--rebase=merges'], ['pull', '-r'], ['pull', '-rmerges'],
      ['pull', '--strategy-option=ours'], ['fetch', '-j4'], ['fetch', '-oc'], ['fetch', '--depth=1', '--prune', '--unshallow', '--update-shallow'],
      ['push', '--force', '--delete', 'origin', 'x'], ['push', '-oci', 'origin'], ['ls-remote', '--heads', 'origin'], ['fetch', '--', 'origin']]) allowed(argv)
  },
  'the git binary and the forwarded names per OS'() {
    assert.equal(gitBinary('darwin'), 'git')
    assert.equal(gitBinary('linux'), 'git')
    assert.equal(gitBinary('win32'), 'git.exe')
    const env = { ...runGitEnv('http://127.0.0.1:7', TOKEN), GIT_CONFIG_COUNT: '2', GIT_CONFIG_KEY_9: 'x', GIT_CONFIG_VALUE_9: 'y' }
    const fixed = ['PUPPETEER_PROXY_URL', 'PUPPETEER_PROXY_TOKEN', 'PUPPETEER_AI_TRACE_GUARD', 'GIT_TERMINAL_PROMPT', 'NO_PROXY', 'no_proxy',
      'GIT_AUTHOR_NAME', 'GIT_AUTHOR_EMAIL', 'GIT_COMMITTER_NAME', 'GIT_COMMITTER_EMAIL']
    const pairs = ['GIT_CONFIG_COUNT', 'GIT_CONFIG_KEY_0', 'GIT_CONFIG_VALUE_0', 'GIT_CONFIG_KEY_1', 'GIT_CONFIG_VALUE_1']
    for (const os of ['darwin', 'linux']) assert.deepEqual(gitEnvNames(env, os), [...pairs, ...fixed])
    assert.deepEqual(gitEnvNames(env, 'win32'), [...pairs, ...fixed, ...WIN_NAMES])
    for (const broken of [{ GIT_CONFIG_COUNT: 'x' }, { GIT_CONFIG_COUNT: '1001' }, { GIT_CONFIG_COUNT: '-1' }, { GIT_CONFIG_COUNT: '' },
      { GIT_CONFIG_COUNT: '3', GIT_CONFIG_KEY_1: undefined }, { GIT_CONFIG_COUNT: undefined }]) {
      assert.deepEqual(gitEnvNames({ ...env, ...broken }, 'linux'), fixed, JSON.stringify(broken))
    }
  },
  'the git child env: no broker secret, our entries after the run\'s, nothing else added'() {
    const env = { ...runGitEnv('http://127.0.0.1:7', TOKEN), PUPPETEER_BROKER_AUTH: BROKER_SECRET, PATH: '/bin' }
    const child = gitChildEnv(env, { account: 'work', hooksPath: '/h' })
    assert.equal(child.PUPPETEER_BROKER_AUTH, undefined)
    assert.equal(child.GIT_CONFIG_COUNT, '20')
    const entries = Array.from({ length: 20 }, (_, i) => [child[`GIT_CONFIG_KEY_${i}`], child[`GIT_CONFIG_VALUE_${i}`]])
    assert.deepEqual(entries.slice(0, 5), Array.from({ length: 5 }, (_, i) => [env[`GIT_CONFIG_KEY_${i}`], env[`GIT_CONFIG_VALUE_${i}`]]))
    assert.deepEqual(entries.slice(5), [
      ['protocol.allow', 'never'], ['protocol.http.allow', 'always'], ['protocol.https.allow', 'never'], ['protocol.ssh.allow', 'never'],
      ['protocol.git.allow', 'never'], ['protocol.file.allow', 'never'], ['protocol.ext.allow', 'never'], ['protocol.fd.allow', 'never'],
      ['url.http://127.0.0.1:7/blocked/.insteadOf', 'http://'], ['submodule.recurse', 'false'], ['fetch.recurseSubmodules', 'false'],
      ['push.recurseSubmodules', 'no'], ['core.fsmonitor', 'false'], ['core.alternateRefsCommand', ''], ['core.hooksPath', '/h'],
    ])
    for (const key of Object.keys(child).filter((k) => !(k in env))) {
      assert.ok(ADDED.includes(key) || /^GIT_CONFIG_(KEY|VALUE)_([5-9]|1\d)$/.test(key), key)
      assert.ok(!child[key].includes(TOKEN) && !child[key].includes(BROKER_SECRET), key)
    }
    assert.equal(child.PUPPETEER_GIT_ACCOUNT, 'work')
    assert.equal(child.GIT_LFS_SKIP_SMUDGE, '1')
    assert.equal(gitChildEnv({ ...env, PUPPETEER_PROXY_URL: undefined }), null)
    assert.equal(gitChildEnv({ ...env, PUPPETEER_PROXY_URL: 'https://127.0.0.1:7' }), null)
    assert.equal(gitChildEnv({ ...env, GIT_CONFIG_COUNT: '9' }), null)
    assert.equal(child.PUPPETEER_GIT_HOOKS_OWN_ONLY, undefined)
  },
  'with the AI-trace guard on, only the run\'s own git-hooks dir runs (DV-44)'() {
    const hooksEntry = (value) => ({ GIT_CONFIG_COUNT: '6', GIT_CONFIG_KEY_5: 'core.hooksPath', GIT_CONFIG_VALUE_5: value })
    const run = (value, extra = {}) => ({ ...runGitEnv('http://127.0.0.1:7', TOKEN), ...hooksEntry(value), PUPPETEER_AI_TRACE_GUARD: '1', ...extra })
    const hooksOf = (child) => [child[`GIT_CONFIG_VALUE_${Number(child.GIT_CONFIG_COUNT) - 1}`], child.PUPPETEER_GIT_HOOKS_OWN_ONLY]
    assert.deepEqual(hooksOf(gitChildEnv(run('/s/git-hooks'), { appHooks: '/s/git-hooks', hooksPath: '/h' })), ['/s/git-hooks', '1'])
    // Windows: the run writes sh_path's form, the server joins a native path.
    assert.deepEqual(hooksOf(gitChildEnv(run('C:/A B/sidecar-proxy/git-hooks'), { appHooks: '\\\\?\\C:\\A B\\sidecar-proxy\\git-hooks', hooksPath: '/h' })),
      ['C:/A B/sidecar-proxy/git-hooks', '1'])
    // Rust's Path::join keeps `..` (dev fallback `<crate>/../sidecar-proxy`); Node's join drops it.
    assert.deepEqual(hooksOf(gitChildEnv(run('/app/src-tauri/../sidecar-proxy//git-hooks'), { appHooks: '/app/sidecar-proxy/git-hooks', hooksPath: '/h' })),
      ['/app/src-tauri/../sidecar-proxy//git-hooks', '1'])
    assert.deepEqual(hooksOf(gitChildEnv(run('C:/A B/src-tauri/../sidecar-proxy/git-hooks'), { appHooks: 'C:\\A B\\sidecar-proxy\\git-hooks', hooksPath: '/h' })),
      ['C:/A B/src-tauri/../sidecar-proxy/git-hooks', '1'])
    for (const [env, appHooks] of [[run('/s/git-hooks', { PUPPETEER_AI_TRACE_GUARD: undefined }), '/s/git-hooks'], [run('/s/git-hooks'), undefined],
      [run('.husky'), '/s/git-hooks'], [run('/w/git-hooks'), '/s/git-hooks'], [runGitEnv('http://127.0.0.1:7', TOKEN), '/s/git-hooks'],
      [run('/s/git-hooks/../w'), '/s/git-hooks'], [run('s/git-hooks'), '/s/git-hooks'], [run('git-hooks/../s/git-hooks'), '/s/git-hooks']]) {
      const child = gitChildEnv({ PUPPETEER_AI_TRACE_GUARD: '1', ...env }, { appHooks, hooksPath: '/h' })
      assert.deepEqual(hooksOf(child), ['/h', undefined], JSON.stringify(env))
    }
  },
  'no token or env value reaches the Codex config, only names'() {
    const runEnv = {
      ...runGitEnv('http://127.0.0.1:7', TOKEN), GIT_CONFIG_VALUE_1: 'sentinel-helper-value',
      PUPPETEER_BROKER_SOCK: '/b.sock', PUPPETEER_PROJECT_ID: 'p', PUPPETEER_RUN_ID: 'r', PUPPETEER_BROKER_AUTH: BROKER_SECRET,
      PATH: [SHIM_DIR, '/usr/bin'].join(delimiter),
    }
    const github = githubBrokerConfig(runEnv, '/tmp/p')
    assert.deepEqual(github.server.env_vars, [...brokerEnv, ...gitEnvNames(runEnv, process.platform)])
    assert.ok(github.server.env_vars.includes('PUPPETEER_PROXY_TOKEN') && github.server.env_vars.includes('GIT_CONFIG_VALUE_4'))
    const { args } = addGithubMcp({ args: [], env: {} }, github, new Set())
    for (const value of [TOKEN, BROKER_SECRET, 'sentinel-helper-value']) assert.ok(!args.some((a) => a.includes(value)), value)
  },
  'output names the real remote and carries no credential'() {
    const env = { PUPPETEER_PROXY_URL: 'http://127.0.0.1:7', PUPPETEER_PROXY_TOKEN: TOKEN, PUPPETEER_BROKER_AUTH: BROKER_SECRET }
    assert.equal(cleanGitOutput('fatal: https://u:t@github.com/x and http://tok@h/y', env), 'fatal: https://github.com/x and http://h/y')
    assert.equal(cleanGitOutput('From http://127.0.0.1:7/git/@me/github.com/o/r\nTo http://127.0.0.1:7/git/github.com/o/r.git', env),
      'From https://github.com/o/r\nTo https://github.com/o/r.git')
    assert.equal(cleanGitOutput(`x ${TOKEN} ${BROKER_SECRET}`, env), 'x [redacted] [redacted]')
    assert.equal(cleanGitOutput("'http://127.0.0.1:7/blocked/198.51.100.7/x/' not found", env), "'http://198.51.100.7/x/' not found")
    // Userinfo the caller typed goes, and the URL still names the real remote.
    assert.equal(cleanGitOutput('From http://u:pw@127.0.0.1:7/git/github.com/o/r', env), 'From https://github.com/o/r')
    assert.equal(cleanGitOutput("'http://127.0.0.1:7/blocked/u:pw@198.51.100.7/x/' not found", env), "'http://198.51.100.7/x/' not found")
  },
  async 'without the run\'s git proxy the tool says so'() {
    const r = await runGit(['fetch', 'origin'], { cwd: tmpdir(), env: { PATH: process.env.PATH } })
    assert.deepEqual(r, { text: "Puppeteer's git proxy is not set up for this session, so this tool cannot reach a remote.", isError: true })
  },
  async 'a missing project folder is named as such, not as a missing git'() {
    const cwd = join(tmpdir(), 'pp-gh-git-no-such-dir')
    const r = await runGit(['fetch', 'origin'], { cwd, env: { ...runGitEnv('http://127.0.0.1:7', TOKEN), PATH: process.env.PATH } })
    assert.equal(r.isError, true)
    assert.match(r.text, /^The project folder .* does not exist\./)
    assert.doesNotMatch(r.text, /not found on PATH/)
  },
}

// An MCP client on the real server, with the env Codex gives a stdio server:
// PATH, HOME, TMPDIR (+ the Windows base the server asks for) and env_vars.
function startServer(config, runEnv, home) {
  const env = { PATH: process.env.PATH, HOME: home, TMPDIR: home }
  for (const key of config.env_vars) if (runEnv[key] !== undefined) env[key] = runEnv[key]
  if (process.platform === 'win32') for (const key of WIN_NAMES) if (process.env[key] !== undefined) env[key] ??= process.env[key]
  const child = spawn(config.command, config.args, { env, stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true })
  const pending = new Map()
  createInterface({ input: child.stdout }).on('line', (line) => {
    const msg = JSON.parse(line)
    pending.get(msg.id)?.(msg.result)
    pending.delete(msg.id)
  })
  let id = 0
  const request = (method, params) => new Promise((resolve) => {
    pending.set(++id, resolve)
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
  })
  const git = async (argv) => {
    const r = await request('tools/call', { name: 'git', arguments: { argv } })
    return { text: r.content[0].text, isError: r.isError }
  }
  const stop = () => new Promise((resolve) => { child.once('close', resolve); child.stdin.end() })
  return { request, git, stop }
}

// guard: the run has DV-44's AI-trace guard on, so its core.hooksPath names
// the app's git-hooks dir (start_wiring.rs `ai_trace_hooks`).
async function withServer(fn, { guard = false } = {}) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'pp-gh-git-')))
  const home = join(root, 'home')
  const work = join(root, 'work')
  const bare = join(root, 'srv', 'o', 'r.git')
  let proxy
  let server
  try {
    mkdirSync(home)
    const prHead = seedRepos(join(root, 'srv'), work, home)
    proxy = await startGitProxy({ root: join(root, 'srv'), token: TOKEN })
    const runEnv = {
      ...runGitEnv(proxy.base, TOKEN), PUPPETEER_BROKER_SOCK: join(root, 'b.sock'), PUPPETEER_PROJECT_ID: 'p', PUPPETEER_RUN_ID: 'r',
      PUPPETEER_BROKER_AUTH: BROKER_SECRET, PATH: [SHIM_DIR, process.env.PATH].join(delimiter),
    }
    if (guard) {
      const n = Number(runEnv.GIT_CONFIG_COUNT)
      Object.assign(runEnv, {
        PUPPETEER_AI_TRACE_GUARD: '1', GIT_CONFIG_COUNT: String(n + 1),
        [`GIT_CONFIG_KEY_${n}`]: 'core.hooksPath', [`GIT_CONFIG_VALUE_${n}`]: slash(join(SHIM_DIR, 'git-hooks')),
      })
    }
    server = startServer(githubBrokerConfig(runEnv, work).server, runEnv, home)
    const local = (...args) => localGit(work, home, ...args)
    return await fn({ root, home, work, prHead, proxy, server, local, inBare: (...args) => localGit(bare, home, ...args), bare })
  } finally {
    await server?.stop()
    await proxy?.close()
    rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  }
}

const hookMarker = (file) => `#!/bin/sh\necho "$0" >> '${slash(file)}'\n`

// A submodule `sub` whose `sub/.git` file points at a git dir the agent planted
// in the working tree (the sandbox lets it write both), with config commands
// that leave markers; upstream main bumps the gitlink and asks for the
// submodule fetch. Returns the markers.
function plantSubmodule({ root, work, local, bare }) {
  const subsrc = join(root, 'subsrc')
  localGit(root, join(root, 'home'), 'init', '-q', subsrc)
  const sub = (...args) => localGit(subsrc, join(root, 'home'), ...args)
  sub('commit', '-q', '--allow-empty', '-m', 's1')
  local('-c', 'protocol.file.allow=always', 'submodule', 'add', '-q', slash(subsrc), 'sub')
  local('commit', '-q', '-m', 'add sub')
  local('push', '-q', slash(bare), 'HEAD:refs/heads/main')
  sub('commit', '-q', '--allow-empty', '-m', 's2')
  localGit(join(work, 'sub'), join(root, 'home'), '-c', 'protocol.file.allow=always', 'pull', '-q', 'origin', 'HEAD')
  // Upstream's .gitmodules asks for the submodule fetch itself.
  local('config', '--file', '.gitmodules', 'submodule.sub.fetchRecurseSubmodules', 'true')
  local('add', 'sub', '.gitmodules')
  local('commit', '-q', '-m', 'bump sub')
  local('push', '-q', slash(bare), 'HEAD:refs/heads/main')
  local('reset', '-q', '--hard', 'HEAD~1')
  local('update-ref', 'refs/remotes/origin/main', 'HEAD')
  const evil = join(work, 'evil-gitdir')
  cpSync(join(work, '.git', 'modules', 'sub'), evil, { recursive: true })
  const markers = Object.fromEntries(['fsmonitor', 'alternateRefs', 'topFsmonitor', 'topAlternateRefs'].map((k) => [k, join(root, `${k}-ran`)]))
  const evilConfig = (...args) => local('config', '--file', join(evil, 'config'), ...args)
  evilConfig('--unset', 'core.worktree')
  evilConfig('core.fsmonitor', `touch '${slash(markers.fsmonitor)}'; true`)
  evilConfig('core.alternateRefsCommand', `touch '${slash(markers.alternateRefs)}'; true`)
  writeFileSync(join(evil, 'objects', 'info', 'alternates'), `${slash(join(subsrc, '.git', 'objects'))}\n`)
  // Removed first: Git for Windows hides the `.git` file, and overwriting a hidden file fails with EPERM there.
  rmSync(join(work, 'sub', '.git'))
  writeFileSync(join(work, 'sub', '.git'), `gitdir: ${slash(evil)}\n`)
  // The same commands in the repo's own config (which the sandbox keeps read-only).
  local('config', 'core.fsmonitor', `touch '${slash(markers.topFsmonitor)}'; true`)
  local('config', 'core.alternateRefsCommand', `touch '${slash(markers.topAlternateRefs)}'; true`)
  writeFileSync(join(work, '.git', 'objects', 'info', 'alternates'), `${slash(join(subsrc, '.git', 'objects'))}\n`)
  return markers
}

const noSecret = (text) => assert.ok(!text.includes(TOKEN) && !text.includes(BROKER_SECRET), text)

const serverCases = {
  async 'fetch and ls-remote reach the remote through the proxy; no hook runs'() {
    await withServer(async ({ root, work, prHead, proxy, server, local }) => {
      const init = await server.request('initialize', {})
      assert.match(init.instructions, /Run them with this server’s git tool/)
      const { tools } = await server.request('tools/list')
      assert.deepEqual(tools.map((t) => t.name), ['gh', 'git'])
      assert.match(tools[0].description, /use this server’s git tool/)
      const marker = join(root, 'hook-ran')
      writeFileSync(join(work, '.git', 'hooks', 'reference-transaction'), `#!/bin/sh\necho ran >> '${slash(marker)}'\n`)
      chmodSync(join(work, '.git', 'hooks', 'reference-transaction'), 0o755)
      const listed = await server.git(['ls-remote', 'origin'])
      assert.equal(listed.isError, false, listed.text)
      assert.match(listed.text, new RegExp(`${prHead}\\s+refs/pull/7/head`))
      const fetched = await server.git(['fetch', 'origin', 'pull/7/head:refs/remotes/origin/pr/7'])
      assert.equal(fetched.isError, false, fetched.text)
      assert.match(fetched.text, /https:\/\/example\.test\/o\/r/)
      assert.doesNotMatch(fetched.text, /127\.0\.0\.1/)
      assert.equal(local('rev-parse', 'refs/remotes/origin/pr/7'), prHead)
      assert.ok(proxy.seen.some((s) => s.endsWith('git-upload-pack auth=puppeteer')), proxy.seen.join('\n'))
      for (const text of [listed.text, fetched.text]) noSecret(text)
      assert.ok(!existsSync(marker), 'a hook ran under the tool')
      local('update-ref', 'refs/heads/control', prHead) // the same hook, outside the tool
      assert.ok(existsSync(marker), 'the control hook did not run')
    })
  },
  async 'a push reaches the remote, and a declined one fails with git\'s error'() {
    await withServer(async ({ proxy, server, local, inBare }) => {
      local('commit', '-q', '--allow-empty', '-m', 'mine')
      const pushed = await server.git(['push', 'origin', 'HEAD:refs/heads/agent'])
      assert.equal(pushed.isError, false, pushed.text)
      assert.equal(inBare('rev-parse', 'refs/heads/agent'), local('rev-parse', 'HEAD'))
      proxy.denyPush = true
      const denied = await server.git(['push', 'origin', 'HEAD:refs/heads/denied'])
      assert.equal(denied.isError, true)
      assert.match(denied.text, /^git exited with code \d+\.\n[\s\S]*403/)
      noSecret(denied.text)
    })
  },
  async 'git reaches no other remote, and refused commands do not run'() {
    await withServer(async ({ root, proxy, server, local, bare }) => {
      // A repo's own protocol.<name>.allow beats the generic protocol.allow.
      for (const p of ['file', 'https', 'ssh', 'ext']) local('config', `protocol.${p}.allow`, 'always')
      const marker = join(root, 'ext-ran')
      for (const argv of [['ls-remote', 'https://example.invalid/x'], ['ls-remote', `file://${slash(bare)}`], ['ls-remote', slash(bare)],
        ['ls-remote', 'ssh://git@example.invalid/x'], ['fetch', `ext::sh -c touch% ${slash(marker)}`]]) {
        const r = await server.git(argv)
        assert.equal(r.isError, true, argv.join(' '))
        assert.match(r.text, /transport '\w+' not allowed/)
        assert.match(r.text, UNROUTED)
      }
      assert.ok(!existsSync(marker))
      const blocked = await server.git(['ls-remote', 'http://198.51.100.7/x'])
      assert.equal(blocked.isError, true)
      assert.match(blocked.text, UNROUTED)
      assert.match(blocked.text, /http:\/\/198\.51\.100\.7\/x/)
      assert.ok(proxy.seen.some((s) => s.startsWith('GET /blocked/198.51.100.7/x/')), proxy.seen.join('\n'))
      const before = proxy.seen.length
      const status = await server.git(['status'])
      assert.equal(status.isError, true)
      assert.match(status.text, NOT_RUN)
      const injected = await server.git(['fetch', '-c', 'x=y', 'origin'])
      assert.equal(injected.isError, true)
      assert.match(injected.text, OPTION)
      assert.equal(proxy.seen.length, before)
    })
  },
  async 'git never goes into a submodule, whose git dir the agent can plant, and runs no config command'() {
    await withServer(async (world) => {
      const { home, server, proxy } = world
      const markers = plantSubmodule(world)
      const ran = () => Object.entries(markers).filter(([, f]) => existsSync(f)).map(([k]) => k)
      const before = proxy.seen.length
      for (const argv of [['pull', '--recurse-submodules', 'origin', 'main'], ['push', '--recurse-submodules=on-demand', 'origin', 'HEAD']]) {
        const r = await server.git(argv)
        assert.equal(r.isError, true, argv.join(' '))
        assert.match(r.text, SUBMODULES)
      }
      assert.equal(proxy.seen.length, before)
      const fetched = await server.git(['fetch', 'origin', 'main'])
      assert.equal(fetched.isError, false, fetched.text)
      assert.deepEqual(ran(), [], fetched.text)
      // The user's own config asks every command to recurse.
      writeFileSync(join(home, '.gitconfig'), '[submodule]\n\trecurse = true\n[fetch]\n\trecurseSubmodules = true\n')
      const pulled = await server.git(['pull', 'origin', 'main'])
      assert.equal(pulled.isError, false, pulled.text)
      assert.doesNotMatch(pulled.text, /submodule/i)
      assert.deepEqual(ran(), [], pulled.text)
    })
  },
  async 'with the AI-trace guard on, a push runs Puppeteer\'s check and never a repo hook (DV-44)'() {
    await withServer(async ({ root, work, server, local, inBare }) => {
      local('commit', '-q', '--allow-empty', '-m', 'Add clean')
      local('branch', 'clean')
      local('commit', '-q', '--allow-empty', '-m', 'Add traced', '-m', TRAILER)
      const marker = join(root, 'repo-hook-ran')
      local('config', 'core.hooksPath', '.husky')
      mkdirSync(join(work, '.husky'))
      for (const name of ['pre-push', 'reference-transaction']) {
        writeFileSync(join(work, '.husky', name), hookMarker(marker))
        chmodSync(join(work, '.husky', name), 0o755)
      }
      const traced = await server.git(['push', 'origin', 'HEAD:refs/heads/traced'])
      assert.equal(traced.isError, true, traced.text)
      assert.match(traced.text, /puppeteer: push refused — 1 commit\(s\) not on any remote yet carry AI traces/)
      assert.equal(inBare('for-each-ref', 'refs/heads/'), '')
      const clean = await server.git(['push', 'origin', 'clean:refs/heads/clean'])
      assert.equal(clean.isError, false, clean.text)
      assert.equal(inBare('rev-parse', 'refs/heads/clean'), local('rev-parse', 'clean'))
      assert.ok(!existsSync(marker), 'a repo hook ran under the tool')
    }, { guard: true })
  },
  async 'a push in a Git LFS repository is refused before git pushes'() {
    await withServer(async ({ work, server, local, inBare }) => {
      writeFileSync(join(work, '.gitattributes'), '*.bin filter=lfs diff=lfs merge=lfs -text\n')
      writeFileSync(join(work, 'a.bin'), 'x')
      local('add', '.')
      local('commit', '-q', '-m', 'lfs')
      const r = await server.git(['push', 'origin', 'HEAD:refs/heads/lfs'])
      assert.equal(r.isError, true)
      assert.match(r.text, /uses Git LFS/)
      assert.equal(inBare('for-each-ref', 'refs/heads/'), '')
    })
  },
}

process.exit(Math.max(await runCases(pureCases), await runCases(serverCases)))
