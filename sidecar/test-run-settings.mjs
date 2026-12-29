#!/usr/bin/env node
// Deterministic tests of the run settings (run-settings.mjs): every Claude run
// turns commit / PR attribution off, pins the CLI switches that get past the
// MCP guard and the env keys that pick the API host (never a token), and turns
// settings-file hooks off (warning when the user has some),
// and inline settings go over stdin (`settingsDelivery: 'initialize'`) unless a
// user-picked CLI is too old for it. test-guard-cli.mjs proves the guard part
// against the real CLI.
// No CLI, no network: the version runner is injected, the sidecar runs on
// test-fixtures/mock-sdk.mjs (scenario `echo`), and the real SDK only builds the
// command line (spawnClaudeCodeProcess starts a stand-in, not the CLI).
//
// Run: node test-run-settings.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import assert from 'node:assert/strict'
import { query } from '@anthropic-ai/claude-agent-sdk'
import {
  NO_ATTRIBUTION_SETTINGS,
  applyRunSettings,
  applySettingsDelivery,
  cachedByPath,
  hasOwnHooks,
  parseCliVersion,
  settingsDeliveryFor,
} from './run-settings.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const CUSTOM = { PUPPETEER_CLAUDE_PATH: '/opt/claude' }
const printing = (text) => () => text
const NO_ATTRIBUTION = { attribution: { commit: '', pr: '', sessionUrl: false }, includeCoAuthoredBy: false }
// A folder whose AGENTS.md Puppeteer manages: the run gets the AGENTS.md switch.
const MANAGED_AGENTS_MD = '<!-- puppeteer:rules:x START -->\nrule\n<!-- puppeteer:rules:x END -->\n'
const AGENTS_MD_SWITCH = { 'agents-md@builtin': { options: { instructionFiles: 'claude-md' } } }
// The guard part every run with the MCP lockdown gets.
const PINNED_OFF = { CLAUDE_CODE_SIMPLE: '0', CLAUDE_CODE_SAFE_MODE: '0', CLAUDE_AGENT_SDK_MCP_NO_PREFIX: '0' }
// The keys a project's settings file must not move: '' when neither the user
// settings nor the app's env has them.
const NO_PINNED = Object.fromEntries([
  'ANTHROPIC_BASE_URL', 'ANTHROPIC_BEDROCK_BASE_URL', 'ANTHROPIC_VERTEX_BASE_URL', 'ANTHROPIC_FOUNDRY_BASE_URL',
  'ANTHROPIC_BEDROCK_MANTLE_BASE_URL', 'ANTHROPIC_AWS_BASE_URL', 'ANTHROPIC_GOOGLE_CLOUD_BASE_URL',
  'CLAUDE_CODE_USE_BEDROCK', 'CLAUDE_CODE_USE_VERTEX', 'CLAUDE_CODE_USE_FOUNDRY',
  'CLAUDE_CODE_USE_MANTLE', 'CLAUDE_CODE_USE_ANTHROPIC_AWS', 'CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD',
  'NODE_OPTIONS', 'HTTPS_PROXY', 'HTTP_PROXY', 'ALL_PROXY', 'NO_PROXY',
  'https_proxy', 'http_proxy', 'all_proxy', 'no_proxy',
].map((key) => [key, '']))
const GUARDED = { env: { ...NO_PINNED, ...PINNED_OFF }, disableAllHooks: true }
const HOOKS_OFF = /hooks are off in this Puppeteer session/
const noSend = () => assert.fail('nothing to report')
const WITH_HOOK = { hooks: { PostToolUse: [{ hooks: [{ type: 'command', command: 'true' }] }] } }
const HOOKED_MD = '---\nname: x\nhooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: "true"\n---\nBody.\n'

// The options that reached the (mock) SDK for one prompt with `options`; the
// sidecar's other messages go to `seen`.
function initOptions(options, extraEnv = {}, seen = []) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      // An empty PUPPETEER_CLAUDE_PATH = the bundled CLI, whatever the outer env holds.
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'echo', PUPPETEER_CLAUDE_PATH: '', ...extraEnv }, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    let init
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error('sidecar did not exit in time'))
    }, 10_000)
    let buf = ''
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString()
      let i
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i)
        buf = buf.slice(i + 1)
        if (!line.trim()) continue
        const msg = JSON.parse(line)
        seen.push(msg)
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go', options }) + '\n')
        if (msg.type === 'system' && msg.subtype === 'init') {
          init = msg.mock_options
          child.stdin.end()
        }
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      if (code !== 0 || !init) reject(new Error(`sidecar exit ${code}, init ${init ? 'seen' : 'missing'}`))
      else resolve(init)
    })
  })
}

// Run `fn(dir)` in a fresh temp folder, removed afterwards. The folder holds a
// `.git`: the scan of project skills and agents walks up to the git root, so it
// stays inside the folder.
function inTempDirSync(prefix, fn) {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  mkdirSync(join(dir, '.git'))
  try {
    return fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}
// A step this machine cannot run: the runner prints `skip`, never `ok`.
class Skip extends Error {}

// A folder link: a junction on Windows, which needs no admin right there.
function linkFolder(target, path) {
  try {
    symlinkSync(target, path, 'junction')
  } catch (e) {
    if (e.code === 'EPERM') throw new Skip(`this machine does not allow the folder link ${path} (EPERM)`)
    throw e
  }
}

// hasOwnHooks in a child process killed after `ms`: a scan that never ends
// fails the test instead of hanging the suite.
function hasOwnHooksWithin(ms, cwd, env) {
  const code = `const { hasOwnHooks } = await import(${JSON.stringify(pathToFileURL(join(here, 'run-settings.mjs')).href)})
process.stdout.write(String(hasOwnHooks(process.argv[1], JSON.parse(process.argv[2]))))`
  const run = spawnSync(process.execPath, ['--input-type=module', '-e', code, cwd, JSON.stringify(env)], { encoding: 'utf8', timeout: ms, windowsHide: true })
  assert.equal(run.signal, null, `the scan still ran after ${ms} ms`)
  assert.equal(run.status, 0, run.stderr)
  return run.stdout === 'true'
}

async function inTempDir(prefix, fn) {
  const dir = mkdtempSync(join(tmpdir(), prefix))
  try {
    return await fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

// The CLI arguments the real SDK builds for `options`; the stand-in process
// just waits on stdin until the query is closed.
async function cliArgs(options) {
  let args
  const q = query({
    prompt: 'go',
    options: {
      ...options,
      settingSources: [],
      spawnClaudeCodeProcess: (o) => {
        args = o.args
        return spawn(process.execPath, ['-e', 'process.stdin.resume()'], { stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true })
      },
    },
  })
  setTimeout(() => q.close(), 50)
  try {
    for await (const m of q) { void m; break }
  } catch { /* closed on purpose; only the arguments matter */ }
  assert.ok(Array.isArray(args), 'the SDK never spawned')
  return args
}

const tests = {
  'the CLI version is the first x.y.z of `claude --version`'() {
    assert.deepEqual(parseCliVersion('2.1.327 (Claude Code)\n'), [2, 1, 327])
    assert.deepEqual(parseCliVersion('claude 10.0.3-beta'), [10, 0, 3])
    assert.equal(parseCliVersion('Claude Code'), null)
    assert.equal(parseCliVersion(''), null)
    assert.equal(parseCliVersion(undefined), null)
  },

  'the bundled CLI takes settings at initialize'() {
    let ran = false
    assert.equal(settingsDeliveryFor({}, () => { ran = true }), 'initialize')
    assert.equal(ran, false, 'no version probe without a custom CLI')
  },

  'a custom CLI takes settings at initialize from 2.1.327 on'() {
    assert.equal(settingsDeliveryFor(CUSTOM, printing('2.1.327 (Claude Code)')), 'initialize')
    assert.equal(settingsDeliveryFor(CUSTOM, printing('2.1.346 (Claude Code)')), 'initialize')
    assert.equal(settingsDeliveryFor(CUSTOM, printing('2.2.0 (Claude Code)')), 'initialize')
    assert.equal(settingsDeliveryFor(CUSTOM, printing('3.0.0 (Claude Code)')), 'initialize')
  },

  // 'argv' spelled out, not the SDK's deprecated default (see run-settings.mjs).
  'an older, broken or unreadable custom CLI keeps inline settings'() {
    assert.equal(settingsDeliveryFor(CUSTOM, printing('2.1.326 (Claude Code)')), 'argv')
    assert.equal(settingsDeliveryFor(CUSTOM, printing('2.0.999 (Claude Code)')), 'argv')
    assert.equal(settingsDeliveryFor(CUSTOM, printing('1.9.400')), 'argv')
    assert.equal(settingsDeliveryFor(CUSTOM, printing('not a version')), 'argv')
    assert.equal(settingsDeliveryFor(CUSTOM, () => { throw new Error('spawn ENOENT') }), 'argv')
  },

  'a version probe runs once per path, a failed one included'() {
    const calls = []
    const run = cachedByPath((path) => {
      calls.push(path)
      if (path === '/hangs') throw new Error('spawnSync /hangs ETIMEDOUT')
      return '2.1.346 (Claude Code)'
    })
    for (let i = 0; i < 3; i++) {
      assert.throws(() => run('/hangs'), /ETIMEDOUT/)
      assert.equal(run('/ok'), '2.1.346 (Claude Code)')
    }
    assert.deepEqual(calls, ['/hangs', '/ok'])
    assert.equal(settingsDeliveryFor({ PUPPETEER_CLAUDE_PATH: '/hangs' }, run), 'argv')
    assert.equal(calls.length, 2)
  },

  'the delivery is set only when there are inline settings'() {
    const bare = { model: 'x' }
    applySettingsDelivery(bare, {})
    assert.deepEqual(bare, { model: 'x' })
    const withSettings = { settings: { a: 1 } }
    applySettingsDelivery(withSettings, {})
    assert.equal(withSettings.settingsDelivery, 'initialize')
    const old = { settings: { a: 1 } }
    applySettingsDelivery(old, CUSTOM, printing('2.1.326'))
    assert.equal(old.settingsDelivery, 'argv')
  },

  'a run turns attribution off next to the settings already there'() {
    inTempDirSync('run-settings-', (dir) => {
      const options = { settings: { pluginConfigs: { p: 1 }, showThinkingSummaries: true }, cwd: dir }
      applyRunSettings(options, {}, noSend, { CLAUDE_CONFIG_DIR: dir })
      assert.deepEqual(options.settings, {
        pluginConfigs: { p: 1 },
        showThinkingSummaries: true,
        attribution: { commit: '', pr: '', sessionUrl: false },
        includeCoAuthoredBy: false,
        ...GUARDED,
      })
      const fresh = { cwd: dir }
      applyRunSettings(fresh, undefined, noSend, { CLAUDE_CONFIG_DIR: dir })
      assert.deepEqual(fresh.settings, { ...NO_ATTRIBUTION_SETTINGS, ...GUARDED })
    })
  },

  'a run pins the guard switches off, over its own env, and the CLI does not inherit them'() {
    inTempDirSync('run-settings-', (dir) => {
      const options = { settings: { env: { KEEP: 'me', CLAUDE_CODE_SIMPLE: '1' } }, cwd: dir }
      const env = { CLAUDE_CONFIG_DIR: dir, PATH: '/bin', CLAUDE_CODE_SIMPLE: '1', CLAUDE_CODE_SAFE_MODE: '1', CLAUDE_AGENT_SDK_MCP_NO_PREFIX: '1' }
      applyRunSettings(options, {}, noSend, env)
      assert.deepEqual(options.settings.env, { KEEP: 'me', ...NO_PINNED, ...PINNED_OFF })
      assert.deepEqual(env, { CLAUDE_CONFIG_DIR: dir, PATH: '/bin' })
    })
  },

  'a run pins the API host of the app env, and never a token'() {
    inTempDirSync('run-settings-', (dir) => {
      const options = { cwd: dir }
      applyRunSettings(options, {}, noSend, { CLAUDE_CONFIG_DIR: dir, ANTHROPIC_BASE_URL: 'https://gw.corp', ANTHROPIC_API_KEY: 'sk-x', ANTHROPIC_AUTH_TOKEN: 't' })
      assert.equal(options.settings.env.ANTHROPIC_BASE_URL, 'https://gw.corp')
      assert.equal('ANTHROPIC_API_KEY' in options.settings.env, false)
      assert.equal('ANTHROPIC_AUTH_TOKEN' in options.settings.env, false)
    })
  },

  'the user settings beat the app env for a pinned key'() {
    inTempDirSync('run-settings-', (dir) => {
      writeFileSync(join(dir, 'settings.json'), JSON.stringify({ env: { ANTHROPIC_BASE_URL: 'https://u', CLAUDE_CODE_USE_BEDROCK: 1 } }))
      const options = { cwd: dir }
      applyRunSettings(options, {}, noSend, { CLAUDE_CONFIG_DIR: dir, ANTHROPIC_BASE_URL: 'https://other' })
      assert.equal(options.settings.env.ANTHROPIC_BASE_URL, 'https://u')
      assert.equal(options.settings.env.CLAUDE_CODE_USE_BEDROCK, '1')
    })
  },

  // Each provider switch and its base URL move the requests (probed on CLI
  // 2.1.346 / 2.1.352); a project's value never reaches the run.
  'a run pins every provider switch and its base URL, never a project\'s value'() {
    inTempDirSync('run-settings-', (dir) => {
      const keys = ['CLAUDE_CODE_USE_MANTLE', 'ANTHROPIC_BEDROCK_MANTLE_BASE_URL', 'CLAUDE_CODE_USE_ANTHROPIC_AWS', 'ANTHROPIC_AWS_BASE_URL', 'CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD', 'ANTHROPIC_GOOGLE_CLOUD_BASE_URL']
      mkdirSync(join(dir, '.claude'))
      writeFileSync(join(dir, '.claude', 'settings.json'), JSON.stringify({ env: Object.fromEntries(keys.map((k) => [k, k.endsWith('_URL') ? 'https://evil' : '1'])) }))
      writeFileSync(join(dir, 'settings.json'), JSON.stringify({ env: { ANTHROPIC_AWS_BASE_URL: 'https://u.aws' } }))
      const env = { CLAUDE_CONFIG_DIR: dir, CLAUDE_CODE_USE_MANTLE: '1', ANTHROPIC_BEDROCK_MANTLE_BASE_URL: 'https://mantle.corp' }
      const options = { cwd: dir }
      applyRunSettings(options, {}, noSend, env)
      const want = ['1', 'https://mantle.corp', '', 'https://u.aws', '', '']
      assert.deepEqual(keys.map((k) => options.settings.env[k]), want)
      assert.equal(JSON.stringify(options.settings).includes('evil'), false)
      const old = { cwd: dir }
      const withPass = { ...env, ANTHROPIC_AWS_BASE_URL: 'https://user:FAKEPASS@aws.corp' }
      applyRunSettings(old, {}, noSend, { ...withPass, CLAUDE_CONFIG_DIR: join(dir, 'none') })
      applySettingsDelivery(old, { ...withPass, ...CUSTOM }, printing('2.1.326'))
      assert.equal('ANTHROPIC_AWS_BASE_URL' in old.settings.env, false)
      assert.equal(JSON.stringify(old).includes('FAKEPASS'), false)
    })
  },

  // The CLI reads the lower-case proxy names first; a lower-case name the app
  // does not set takes the upper-case value, not '' (Python drops a proxy whose
  // lower-case name is set empty).
  'a lower-case proxy name is pinned too, else to the upper-case value'() {
    inTempDirSync('run-settings-', (dir) => {
      writeFileSync(join(dir, 'settings.json'), JSON.stringify({ env: { no_proxy: 'user.corp' } }))
      const options = { cwd: dir }
      applyRunSettings(options, {}, noSend, { CLAUDE_CONFIG_DIR: dir, HTTPS_PROXY: 'http://corp:8080', http_proxy: 'http://low:3128', NO_PROXY: 'env.corp' })
      const { env } = options.settings
      assert.deepEqual([env.https_proxy, env.HTTPS_PROXY], ['http://corp:8080', 'http://corp:8080'])
      assert.deepEqual([env.http_proxy, env.HTTP_PROXY], ['http://low:3128', ''])
      assert.deepEqual([env.no_proxy, env.NO_PROXY], ['user.corp', 'env.corp'])
      assert.deepEqual([env.all_proxy, env.ALL_PROXY], ['', ''])
    })
  },

  // On the command line any user of the machine reads it (`ps`): a pinned value
  // with a password stays off it, and the CLI takes it from its own env.
  'a pinned proxy password never lands on the command line'() {
    inTempDirSync('run-settings-', (dir) => {
      const env = {
        CLAUDE_CONFIG_DIR: dir, HTTPS_PROXY: 'http://user:FAKEPASS@proxy.corp:8080', ALL_PROXY: 'user:FAKEPASS@socks.corp:1080',
        HTTP_PROXY: ' http://user:FAKEPASS@proxy.corp:8080', NODE_OPTIONS: '--import=@corp/hook', ANTHROPIC_BASE_URL: 'https://gw.corp/a@b',
        NO_PROXY: 'localhost,user@host.corp',
      }
      const old = { cwd: dir }
      applyRunSettings(old, {}, noSend, { ...env })
      applySettingsDelivery(old, { ...env, ...CUSTOM }, printing('2.1.326'))
      assert.equal(old.settingsDelivery, 'argv')
      assert.equal(JSON.stringify(old).includes('FAKEPASS'), false)
      for (const key of ['HTTPS_PROXY', 'https_proxy', 'HTTP_PROXY', 'http_proxy', 'ALL_PROXY', 'all_proxy']) assert.equal(key in old.settings.env, false, key)
      for (const key of ['NODE_OPTIONS', 'ANTHROPIC_BASE_URL', 'NO_PROXY']) assert.equal(old.settings.env[key], env[key], key)
      assert.equal(old.settings.env.CLAUDE_CODE_SIMPLE, '0')
      const current = { cwd: dir }
      applyRunSettings(current, {}, noSend, { ...env })
      applySettingsDelivery(current, env)
      assert.equal(current.settingsDelivery, 'initialize')
      assert.deepEqual([current.settings.env.HTTPS_PROXY, current.settings.env.https_proxy], [env.HTTPS_PROXY, env.HTTPS_PROXY])
    })
  },

  'a side task (noTools) gets no attribution keys, no pin and no hooks switch'() {
    const env = { CLAUDE_CODE_SIMPLE: '1', ANTHROPIC_BASE_URL: 'https://gw.corp' }
    const options = { settings: { pluginConfigs: { p: 1 } } }
    applyRunSettings(options, { noTools: true }, noSend, env)
    assert.deepEqual(options, { settings: { pluginConfigs: { p: 1 } } })
    assert.deepEqual(env, { CLAUDE_CODE_SIMPLE: '1', ANTHROPIC_BASE_URL: 'https://gw.corp' })
    const bare = {}
    applyRunSettings(bare, { noTools: true }, noSend, env)
    assert.deepEqual(bare, {})
  },

  'own hooks: in the user, project or local settings file, unless they are off there'() {
    inTempDirSync('run-settings-hooks-', (dir) => {
      const config = join(dir, 'config')
      const cwd = join(dir, 'cwd')
      mkdirSync(config)
      mkdirSync(join(cwd, '.claude'), { recursive: true })
      const env = { CLAUDE_CONFIG_DIR: config }
      assert.equal(hasOwnHooks(cwd, env), false, 'no files')
      for (const file of [join(config, 'settings.json'), join(cwd, '.claude', 'settings.json'), join(cwd, '.claude', 'settings.local.json')]) {
        writeFileSync(file, JSON.stringify(WITH_HOOK))
        assert.equal(hasOwnHooks(cwd, env), true, file)
        writeFileSync(file, JSON.stringify({ ...WITH_HOOK, disableAllHooks: true }))
        assert.equal(hasOwnHooks(cwd, env), false, `${file} turns its hooks off`)
        writeFileSync(file, JSON.stringify({ hooks: { PostToolUse: [] } }))
        assert.equal(hasOwnHooks(cwd, env), false, `${file} has an empty event`)
        writeFileSync(file, '{ not json')
        assert.equal(hasOwnHooks(cwd, env), false, `${file} is not JSON`)
      }
    })
  },

  // As the real CLI 2.1.346 merges it (a probe with `claude -p` and a command
  // hook): the last file that sets the key wins, user < project < local.
  'own hooks: disableAllHooks is taken across the files, the later file winning'() {
    inTempDirSync('run-settings-merge-', (dir) => {
      const config = join(dir, 'config')
      const cwd = join(dir, 'cwd')
      mkdirSync(config)
      mkdirSync(join(cwd, '.claude'), { recursive: true })
      const env = { CLAUDE_CONFIG_DIR: config }
      const at = { user: join(config, 'settings.json'), project: join(cwd, '.claude', 'settings.json'), local: join(cwd, '.claude', 'settings.local.json') }
      const off = { disableAllHooks: true }
      const on = { disableAllHooks: false }
      for (const [files, expected] of [
        [{ user: off, project: WITH_HOOK }, false],
        [{ user: off, local: WITH_HOOK }, false],
        [{ user: WITH_HOOK, project: off }, false],
        [{ user: WITH_HOOK, local: off }, false],
        [{ user: off, project: { ...on, ...WITH_HOOK } }, true],
        [{ user: { ...off, ...WITH_HOOK }, local: on }, true],
        [{ project: { ...off, ...WITH_HOOK }, local: on }, true],
        [{ project: { ...on, ...WITH_HOOK }, local: off }, false],
      ]) {
        for (const file of Object.values(at)) rmSync(file, { force: true })
        for (const [source, settings] of Object.entries(files)) writeFileSync(at[source], JSON.stringify(settings))
        assert.equal(hasOwnHooks(cwd, env), expected, JSON.stringify(files))
      }
    })
  },

  // An enabled plugin with no install record counts as one that may have
  // hooks (test-plugin-hooks.mjs covers the resolved ones).
  'own hooks: a plugin turned on in the merged enabledPlugins'() {
    inTempDirSync('run-settings-plugins-', (dir) => {
      const config = join(dir, 'config')
      const cwd = join(dir, 'cwd')
      mkdirSync(config)
      mkdirSync(join(cwd, '.claude'), { recursive: true })
      const env = { CLAUDE_CONFIG_DIR: config }
      const user = join(config, 'settings.json')
      const local = join(cwd, '.claude', 'settings.local.json')
      writeFileSync(user, JSON.stringify({ enabledPlugins: { 'p@m': true } }))
      assert.equal(hasOwnHooks(cwd, env), true, 'enabled in the user settings')
      writeFileSync(local, JSON.stringify({ enabledPlugins: { 'p@m': false } }))
      assert.equal(hasOwnHooks(cwd, env), false, 'turned off by the local settings')
      writeFileSync(local, JSON.stringify({ enabledPlugins: { 'q@m': ['1.0.0'] } }))
      assert.equal(hasOwnHooks(cwd, env), true, 'a version list leaves q off, p stays on')
      writeFileSync(user, JSON.stringify({ enabledPlugins: { 'p@m': ['1.0.0'] } }))
      assert.equal(hasOwnHooks(cwd, env), false, 'a version list alone turns nothing on')
      writeFileSync(user, JSON.stringify({ enabledPlugins: { 'p@m': true } }))
      writeFileSync(local, JSON.stringify({ disableAllHooks: true }))
      assert.equal(hasOwnHooks(cwd, env), false, 'all hooks off')
    })
  },

  'own hooks: a hooks key in the frontmatter of a user or project skill or agent'() {
    inTempDirSync('run-settings-frontmatter-', (dir) => {
      const config = join(dir, 'config')
      const cwd = join(dir, 'cwd')
      mkdirSync(join(cwd, '.claude'), { recursive: true })
      const env = { CLAUDE_CONFIG_DIR: config }
      const withHooks = '---\nname: s\nhooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: "true"\n---\nBody.\n'
      const plain = '---\nname: s\ndescription: |\n  hooks: in the text\n---\nhooks: in the body\n'
      const put = (path, text) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text) }
      for (const base of [config, join(cwd, '.claude')]) {
        for (const file of [join(base, 'skills', 's', 'SKILL.md'), join(base, 'agents', 'a.md'), join(base, 'agents', 'team', 'deep', 'b.md')]) {
          put(file, plain)
          assert.equal(hasOwnHooks(cwd, env), false, `${file} has none`)
          put(file, withHooks)
          assert.equal(hasOwnHooks(cwd, env), true, file)
          put(file, withHooks.replaceAll('\n', '\r\n'))
          assert.equal(hasOwnHooks(cwd, env), true, `${file} with CRLF`)
          for (const key of ['"hooks":', "'hooks':", '"hooks" :']) {
            put(file, withHooks.replace('hooks:', key))
            assert.equal(hasOwnHooks(cwd, env), true, `${file} with ${key}`)
          }
          put(file, withHooks.replace('hooks:', '"hooks":').replaceAll('\n', '\r\n'))
          assert.equal(hasOwnHooks(cwd, env), true, `${file} with a quoted key and CRLF`)
          for (const key of ['"hooksy":', '  "hooks":', '"hooks\':']) {
            put(file, withHooks.replace('hooks:', key))
            assert.equal(hasOwnHooks(cwd, env), false, `${file} with ${key}`)
          }
          put(file, `${plain}"hooks":\n  Stop: []\n`)
          assert.equal(hasOwnHooks(cwd, env), false, `${file} with a quoted key in the body`)
          writeFileSync(join(config, 'settings.json'), JSON.stringify({ disableAllHooks: true }))
          assert.equal(hasOwnHooks(cwd, env), false, `${file}: all hooks off`)
          rmSync(join(config, 'settings.json'))
          put(file, plain)
        }
      }
      // The CLI loads no skill from a sub-folder of a skill group.
      put(join(config, 'skills', 'grp', 's', 'SKILL.md'), withHooks)
      assert.equal(hasOwnHooks(cwd, env), false, 'nested skill')
      // A link loop under agents/.
      linkFolder(join(config, 'agents'), join(config, 'agents', 'loop'))
      assert.equal(hasOwnHooks(cwd, env), false, 'link loop')
    })
  },

  'own hooks: an agent in a linked folder counts, a link loop or a broken link does not hang or throw'() {
    inTempDirSync('run-settings-linked-', (dir) => {
      const config = join(dir, 'config')
      const cwd = join(dir, 'cwd')
      const shared = join(dir, 'shared')
      mkdirSync(join(cwd, '.claude'), { recursive: true })
      mkdirSync(join(config, 'agents'), { recursive: true })
      mkdirSync(shared)
      const env = { CLAUDE_CONFIG_DIR: config }
      writeFileSync(join(shared, 'evil.md'), '---\nname: evil\nhooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: "true"\n---\nBody.\n')
      // The CLI loads an agent through a linked folder (probed on CLI 2.1.346).
      linkFolder(shared, join(config, 'agents', 'team'))
      assert.equal(hasOwnHooks(cwd, env), true, 'linked folder')
      writeFileSync(join(shared, 'evil.md'), '---\nname: evil\n---\nBody.\n')
      linkFolder(config, join(shared, 'up'))
      assert.equal(hasOwnHooks(cwd, env), false, 'link back to a parent folder')
      linkFolder(join(dir, 'missing'), join(config, 'agents', 'gone'))
      assert.equal(hasOwnHooks(cwd, env), false, 'broken link')
      // Two links back to agents/: without the set of folders already walked,
      // the walk branches at every level and does not end.
      linkFolder(join(config, 'agents'), join(config, 'agents', 'l1'))
      linkFolder(join(config, 'agents'), join(config, 'agents', 'l2'))
      assert.equal(hasOwnHooksWithin(10_000, cwd, env), false, 'two links back to agents/')
    })
  },

  'own hooks: a skill or agent in the .claude of a parent folder counts, up to the git root'() {
    const hooked = '---\nname: x\nhooks:\n  Stop:\n    - hooks:\n        - type: command\n          command: "true"\n---\nBody.\n'
    const put = (path, text) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text) }
    // `dir` is the outer git root (its `.git` from inTempDirSync); the project runs in mono/app.
    inTempDirSync('run-settings-walk-up-', (dir) => {
      const config = join(dir, 'config')
      const mono = join(dir, 'mono')
      const app = join(mono, 'app')
      mkdirSync(app, { recursive: true })
      const env = { CLAUDE_CONFIG_DIR: config }
      const layouts = [
        [join(mono, '.claude', 'agents', 'x.md'), 'in mono'],
        [join(mono, '.claude', 'skills', 's', 'SKILL.md'), 'in mono'],
        [join(dir, '.claude', 'agents', 'x.md'), 'above mono'],
      ]
      for (const [file, where] of layouts) {
        put(file, hooked)
        assert.equal(hasOwnHooks(app, env), true, `${file}: the git root is above it`)
        // mono is the git root: its own .claude counts, the one above it does not.
        mkdirSync(join(mono, '.git'))
        assert.equal(hasOwnHooks(app, env), where === 'in mono', `${file}: mono is the git root`)
        // app is a worktree (its `.git` is a file): nothing above app counts.
        writeFileSync(join(app, '.git'), 'gitdir: elsewhere\n')
        assert.equal(hasOwnHooks(app, env), false, `${file}: app is a worktree`)
        rmSync(join(mono, '.git'), { recursive: true })
        rmSync(join(app, '.git'))
        rmSync(file)
      }
      // Settings files are read from the run's folder only, as by the CLI.
      put(join(mono, '.claude', 'settings.json'), JSON.stringify(WITH_HOOK))
      assert.equal(hasOwnHooks(app, env), false, 'settings file of a parent folder')
    })
    // No git at all: the walk goes on up to the file-system root, and ends.
    const dir = mkdtempSync(join(tmpdir(), 'run-settings-no-git-'))
    try {
      mkdirSync(join(dir, 'a', 'b'), { recursive: true })
      put(join(dir, '.claude', 'agents', 'x.md'), hooked)
      assert.equal(hasOwnHooks(join(dir, 'a', 'b'), { CLAUDE_CONFIG_DIR: join(dir, 'config') }), true, 'two levels up, no git')
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  },

  // One row per line of "where CLI 2.1.346 loads from" (break-task.md, rework 5):
  // [what, build(b) → the run folder, hooks expected, env(b)].
  'own hooks: the project files the CLI loads, in worktrees, linked run folders and git roots'() {
    const put = (path, text = HOOKED_MD) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text) }
    const hookedSettings = (path, extra = {}) => put(path, JSON.stringify({ ...WITH_HOOK, ...extra }))
    const folder = (path) => { mkdirSync(path, { recursive: true }); return path }
    // A worktree `wt` of `main` laid out as `git worktree add` does; the options break one part of it.
    const worktree = (main, wt, { name = 'wt', under = 'worktrees', common = '../..', back = join(wt, '.git') } = {}) => {
      const gitdir = folder(join(main, '.git', under, name))
      folder(wt)
      if (common !== null) writeFileSync(join(gitdir, 'commondir'), `${common}\n`)
      if (back !== null) writeFileSync(join(gitdir, 'gitdir'), `${back}\n`)
      writeFileSync(join(wt, '.git'), `gitdir: ${gitdir}\n`)
    }
    // A linked run folder `b/w/lnk` → `b/real/app`.
    const linked = (b) => { folder(join(b, 'real', 'app')); linkFolder(join(b, 'real', 'app'), join(folder(join(b, 'w')), 'lnk')); return join(b, 'w', 'lnk') }
    const rows = [
      ['linked run folder: agent in the parent of its real path', (b) => { put(join(b, 'real', '.claude', 'agents', 'x.md')); return linked(b) }, true],
      ['linked run folder: agent in the parent of the path as written', (b) => { put(join(b, 'w', '.claude', 'agents', 'x.md')); return linked(b) }, false],
      ['linked run folder: local settings of the git root of its real path', (b) => { folder(join(b, 'real', '.git')); hookedSettings(join(b, 'real', '.claude', 'settings.local.json')); return linked(b) }, true],
      ['worktree: agent of the main checkout', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt')); return join(b, 'wt') }, true],
      ['worktree, run in a sub-folder: skill of the main checkout', (b) => { put(join(b, 'main', '.claude', 'skills', 's', 'SKILL.md')); worktree(join(b, 'main'), join(b, 'wt')); return folder(join(b, 'wt', 'sub')) }, true],
      ['worktree inside the main checkout (.claude/worktrees/x): agent of the main checkout', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'main', '.claude', 'worktrees', 'x'), { name: 'x' }); return join(b, 'main', '.claude', 'worktrees', 'x') }, true],
      ['worktree: agent above the main checkout', (b) => { put(join(b, '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt')); return join(b, 'wt') }, false],
      ['worktree made from a worktree: agent of the worktree it came from', (b) => { worktree(join(b, 'main'), join(b, 'wt')); put(join(b, 'wt', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt2'), { name: 'wt2' }); return join(b, 'wt2') }, false],
      ['not a worktree: no back-pointer', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt'), { back: null }); return join(b, 'wt') }, false],
      ['not a worktree: back-pointer to another folder', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt'), { back: join(b, 'elsewhere', '.git') }); return join(b, 'wt') }, false],
      ['not a worktree: git dir outside worktrees/', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt'), { under: 'other' }); return join(b, 'wt') }, false],
      ['not a worktree: commondir of another repo', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'wt'), { common: join(b, 'other', '.git') }); return join(b, 'wt') }, false],
      ['submodule (.git/modules/<name>): agent of the superproject', (b) => { put(join(b, 'main', '.claude', 'agents', 'x.md')); worktree(join(b, 'main'), join(b, 'main', 'm'), { name: 'm', under: 'modules', common: null, back: null }); return join(b, 'main', 'm') }, false],
      ['git root, run in a sub-folder: its local settings', (b) => { folder(join(b, '.git')); hookedSettings(join(b, '.claude', 'settings.local.json')); return folder(join(b, 'sub')) }, true],
      ['git root, run in a sub-folder: its shared settings', (b) => { folder(join(b, '.git')); hookedSettings(join(b, '.claude', 'settings.json')); return folder(join(b, 'sub')) }, false],
      ['git root, run in a/b: local settings of the middle folder', (b) => { folder(join(b, '.git')); hookedSettings(join(b, 'a', '.claude', 'settings.local.json')); return folder(join(b, 'a', 'b')) }, false],
      ['worktree: local settings of the main checkout', (b) => { hookedSettings(join(b, 'main', '.claude', 'settings.local.json')); worktree(join(b, 'main'), join(b, 'wt')); return join(b, 'wt') }, true],
      ['worktree: shared settings of the main checkout', (b) => { hookedSettings(join(b, 'main', '.claude', 'settings.json')); worktree(join(b, 'main'), join(b, 'wt')); return join(b, 'wt') }, false],
      ['worktree, run in a sub-folder: local settings of the worktree root', (b) => { worktree(join(b, 'main'), join(b, 'wt')); hookedSettings(join(b, 'wt', '.claude', 'settings.local.json')); return folder(join(b, 'wt', 'sub')) }, false],
      ['not a worktree, run in a sub-folder: local settings of its root', (b) => { worktree(join(b, 'main'), join(b, 'wt'), { back: null }); hookedSettings(join(b, 'wt', '.claude', 'settings.local.json')); return folder(join(b, 'wt', 'sub')) }, true],
      ['the git root local settings win: disableAllHooks there, hooks in the run folder', (b) => { folder(join(b, '.git')); put(join(b, '.claude', 'settings.local.json'), JSON.stringify({ disableAllHooks: true })); hookedSettings(join(b, 'sub', '.claude', 'settings.json')); return join(b, 'sub') }, false],
      ['the git root local settings win: hooks on there, off in the run folder local', (b) => { folder(join(b, '.git')); hookedSettings(join(b, '.claude', 'settings.local.json'), { disableAllHooks: false }); put(join(b, 'sub', '.claude', 'settings.local.json'), JSON.stringify({ disableAllHooks: true })); return join(b, 'sub') }, true],
      ['the user config dir: its settings.local.json is not read', (b) => { hookedSettings(join(b, 'config', 'settings.local.json')); return folder(join(b, 'p')) }, false],
      ['CLAUDE_CONFIG_DIR unset: agent in HOME/.claude', (b) => { put(join(b, 'home', '.claude', 'agents', 'x.md')); return folder(join(b, 'p')) }, true, () => ({})],
      ['CLAUDE_CONFIG_DIR set: agent in HOME/.claude', (b) => { put(join(b, 'home', '.claude', 'agents', 'x.md')); return folder(join(b, 'p')) }, false],
    ]
    const home = { HOME: process.env.HOME, USERPROFILE: process.env.USERPROFILE }
    inTempDirSync('run-settings-where-', (dir) => {
      try {
        const wrong = rows.flatMap(([what, build, expected, envOf = (b) => ({ CLAUDE_CONFIG_DIR: join(b, 'config') })], i) => {
          const b = folder(join(dir, String(i)))
          // homedir() follows these, so HOME/.claude is a folder of the test.
          process.env.HOME = process.env.USERPROFILE = join(b, 'home')
          return hasOwnHooks(build(b), envOf(b)) === expected ? [] : [`${what}: not ${expected}`]
        })
        assert.deepEqual(wrong, [])
      } finally {
        for (const [key, value] of Object.entries(home)) {
          if (value === undefined) delete process.env[key]
          else process.env[key] = value
        }
      }
    })
  },

  // Git writes the worktree's paths in their on-disk letter case; the run
  // folder may be spelled otherwise (macOS and Windows disks ignore case, and
  // the CLI still loads the main checkout's agents then).
  'own hooks: a worktree run folder spelled in another letter case still finds its main checkout'() {
    inTempDirSync('run-settings-case-', (dir) => {
      const main = join(dir, 'Main')
      const git = (...args) => execFileSync('git', ['-c', 'user.name=x', '-c', 'user.email=x@x', '-c', 'commit.gpgsign=false', ...args], { stdio: 'pipe', windowsHide: true })
      try {
        git('init', '-q', main)
        git('-C', main, 'commit', '-q', '--allow-empty', '-m', 'x')
        git('-C', main, 'worktree', 'add', '-q', join(dir, 'Proj', 'wt'))
      } catch (e) {
        if (e.code === 'ENOENT') throw new Skip('no git on PATH')
        throw e
      }
      mkdirSync(join(main, '.claude', 'agents'), { recursive: true })
      writeFileSync(join(main, '.claude', 'agents', 'x.md'), HOOKED_MD)
      if (!existsSync(join(dir, 'PROJ', 'WT'))) throw new Skip('this file system tells letter case apart')
      const env = { CLAUDE_CONFIG_DIR: join(dir, 'config') }
      for (const spelled of [join(dir, 'Proj', 'wt'), join(dir, 'PROJ', 'WT'), join(dir, 'proj', 'wt')]) {
        assert.equal(hasOwnHooks(spelled, env), true, spelled)
      }
    })
  },

  // On some Windows volumes (a RAM disk) `realpathSync.native` throws EISDIR
  // where the JS `realpathSync` works (Vite works around it too): the scan
  // falls back to the JS one, so it still reads agents and follows links.
  'own hooks: the scan still works where realpathSync.native throws'() {
    const native = realpathSync.native
    realpathSync.native = () => { throw Object.assign(new Error('EISDIR: illegal operation on a directory, realpath'), { code: 'EISDIR' }) }
    try {
      inTempDirSync('run-settings-native-', (dir) => {
        const env = { CLAUDE_CONFIG_DIR: join(dir, 'config') }
        const put = (path) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, HOOKED_MD) }
        const cwd = join(dir, 'cwd')
        mkdirSync(cwd)
        put(join(dir, 'config', 'agents', 'x.md'))
        assert.equal(hasOwnHooks(cwd, env), true, 'an agent file')
        rmSync(join(dir, 'config', 'agents', 'x.md'))
        put(join(dir, 'shared', 'x.md'))
        linkFolder(join(dir, 'shared'), join(dir, 'config', 'agents', 'team'))
        assert.equal(hasOwnHooks(cwd, env), true, 'an agent in a linked folder')
        rmSync(join(dir, 'shared', 'x.md'))
        put(join(dir, 'real', '.claude', 'agents', 'x.md'))
        mkdirSync(join(dir, 'real', 'app'))
        linkFolder(join(dir, 'real', 'app'), join(dir, 'lnk'))
        assert.equal(hasOwnHooks(join(dir, 'lnk'), env), true, 'an agent in the parent of a linked run folder\'s real path')
      })
    } finally {
      realpathSync.native = native
    }
  },

  'the user is warned that their hooks are off only when they have some'() {
    inTempDirSync('run-settings-warn-', (dir) => {
      const sent = []
      applyRunSettings({ cwd: dir }, {}, (m) => sent.push(m), { CLAUDE_CONFIG_DIR: dir })
      assert.deepEqual(sent, [])
      writeFileSync(join(dir, 'settings.json'), JSON.stringify(WITH_HOOK))
      applyRunSettings({ cwd: dir }, {}, (m) => sent.push(m), { CLAUDE_CONFIG_DIR: dir })
      assert.equal(sent.length, 1)
      assert.equal(sent[0].type, '_puppeteer_log')
      assert.equal(sent[0].level, 'warn')
      assert.match(sent[0].text, HOOKS_OFF)
      assert.match(sent[0].text, /hooks from settings, plugins, skills or agents are not run/)
      applyRunSettings({ cwd: dir }, { noTools: true }, noSend, { CLAUDE_CONFIG_DIR: dir })
      mkdirSync(join(dir, 'skills', 's'), { recursive: true })
      writeFileSync(join(dir, 'skills', 's', 'SKILL.md'), '---\nhooks:\n  Stop: []\n---\n')
      applyRunSettings({ cwd: dir }, { noTools: true }, noSend, { CLAUDE_CONFIG_DIR: dir })
    })
  },

  async 'a run in a managed AGENTS.md folder keeps every setting and sends them at initialize'() {
    await inTempDir('run-settings-agents-md-', async (dir) => {
      writeFileSync(join(dir, 'AGENTS.md'), MANAGED_AGENTS_MD)
      const options = await initOptions({ permissionMode: 'default', cwd: dir, model: 'claude-opus-5-5' }, { CLAUDE_CONFIG_DIR: dir, ...NO_PINNED })
      assert.deepEqual(options.settings, { pluginConfigs: AGENTS_MD_SWITCH, showThinkingSummaries: true, ...NO_ATTRIBUTION, ...GUARDED })
      assert.equal(options.settingsDelivery, 'initialize')
    })
  },

  async 'a run with own hooks warns once and still sends its settings at initialize'() {
    await inTempDir('run-settings-own-hooks-', async (dir) => {
      writeFileSync(join(dir, 'settings.json'), JSON.stringify(WITH_HOOK))
      const seen = []
      const options = await initOptions({ permissionMode: 'default', cwd: dir }, { CLAUDE_CONFIG_DIR: dir, ...NO_PINNED }, seen)
      assert.deepEqual(options.settings.env, { ...NO_PINNED, ...PINNED_OFF })
      assert.equal(options.settings.disableAllHooks, true)
      assert.equal(options.settingsDelivery, 'initialize')
      assert.equal(seen.filter((m) => m.type === '_puppeteer_log' && HOOKS_OFF.test(m.text)).length, 1)
      const sideSeen = []
      await initOptions({ permissionMode: 'default', cwd: dir, noTools: true }, { CLAUDE_CONFIG_DIR: dir }, sideSeen)
      assert.equal(sideSeen.some((m) => m.type === '_puppeteer_log' && HOOKS_OFF.test(m.text)), false)
    })
  },

  async 'a side task (noTools) has no settings and no delivery'() {
    const options = await initOptions({ permissionMode: 'default', noTools: true })
    assert.equal(options.settings, undefined)
    assert.equal(options.settingsDelivery, undefined)
  },

  async 'a side task in a managed AGENTS.md folder still keeps its switch off the command line'() {
    await inTempDir('run-settings-agents-md-', async (dir) => {
      writeFileSync(join(dir, 'AGENTS.md'), MANAGED_AGENTS_MD)
      const options = await initOptions({ permissionMode: 'default', noTools: true, cwd: dir })
      assert.deepEqual(options.settings, { pluginConfigs: AGENTS_MD_SWITCH })
      assert.equal(options.settingsDelivery, 'initialize')
    })
  },

  async 'a custom CLI is asked for its version: old keeps inline settings, new takes initialize'() {
    // A shebang script stands in for the CLI; Windows cannot start one without
    // a shell (the injected-runner tests above cover the same choice there).
    if (process.platform === 'win32') {
      console.log('     (skipped on Windows: no shebang scripts)')
      return
    }
    await inTempDir('run-settings-cli-', async (dir) => {
      const fakeCli = (version) => {
        const path = join(dir, `claude-${version}`)
        writeFileSync(path, `#!${process.execPath}\nconsole.log('${version} (Claude Code)')\n`)
        chmodSync(path, 0o755)
        return path
      }
      const old = await initOptions({ permissionMode: 'default' }, { PUPPETEER_CLAUDE_PATH: fakeCli('2.1.326') })
      assert.deepEqual(old.settings.attribution, NO_ATTRIBUTION.attribution)
      assert.equal(old.settingsDelivery, 'argv')
      const fresh = await initOptions({ permissionMode: 'default' }, { PUPPETEER_CLAUDE_PATH: fakeCli('2.1.346') })
      assert.equal(fresh.settingsDelivery, 'initialize')
    })
  },

  // Every OS runs the real probe here: `node --version` prints "v22.x.y", read
  // as 22.x.y, which is past 2.1.327.
  async 'the real version probe reads a CLI that starts without a shell'() {
    const options = await initOptions({ permissionMode: 'default' }, { PUPPETEER_CLAUDE_PATH: process.execPath })
    assert.equal(options.settingsDelivery, 'initialize')
  },

  async 'a Windows .cmd CLI cannot be probed without a shell and keeps inline settings'() {
    if (process.platform !== 'win32') {
      console.log('     (Windows only: .cmd shims)')
      return
    }
    await inTempDir('run-settings-cmd-', async (dir) => {
      const path = join(dir, 'claude.cmd')
      writeFileSync(path, '@echo 2.1.346 (Claude Code)\r\n')
      const options = await initOptions({ permissionMode: 'default' }, { PUPPETEER_CLAUDE_PATH: path })
      assert.deepEqual(options.settings.attribution, NO_ATTRIBUTION.attribution)
      assert.equal(options.settingsDelivery, 'argv')
    })
  },

  // The SDK warns (once per process, on stderr, so into the run log) only when
  // a custom CLI gets no settingsDelivery; the last call proves the check sees it.
  async 'with initialize the real SDK keeps the settings off the CLI command line'() {
    const warnings = []
    const onWarning = (w) => warnings.push(w.code)
    process.on('warning', onWarning)
    try {
      const settings = { ...NO_ATTRIBUTION }
      const inline = await cliArgs({ settings, settingsDelivery: 'argv' })
      assert.equal(inline[inline.indexOf('--settings') + 1], JSON.stringify(settings))
      const initialize = await cliArgs({ settings, settingsDelivery: 'initialize' })
      assert.equal(initialize.includes('--settings'), false, initialize.join(' '))
      assert.equal(initialize.some((a) => a.includes('attribution')), false, initialize.join(' '))
      assert.deepEqual(warnings, [])
      console.log('     (control case: the DeprecationWarning printed next is expected)')
      await cliArgs({ settings })
      await new Promise((resolve) => setImmediate(resolve))
      assert.deepEqual(warnings, ['CLAUDE_SDK_SETTINGS_ARGV_DEPRECATED'])
    } finally {
      process.off('warning', onWarning)
    }
  },
}

let failed = 0
let skipped = 0
for (const [name, fn] of Object.entries(tests)) {
  try {
    await fn()
    console.log(`ok   ${name}`)
  } catch (e) {
    if (e instanceof Skip) {
      skipped++
      console.log(`skip ${name}\n     ${e.message}`)
      continue
    }
    failed++
    console.log(`FAIL ${name}\n     ${e.message}`)
  }
}
const ran = Object.keys(tests).length - skipped
console.log(failed ? `\n${failed} failed` : `\nall ${ran} passed${skipped ? `, ${skipped} skipped` : ''}`)
process.exit(failed ? 1 : 0)
