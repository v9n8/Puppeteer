#!/usr/bin/env node
// Deterministic tests of the run settings (run-settings.mjs): every Claude run
// turns commit / PR attribution off, and inline settings go over stdin
// (`settingsDelivery: 'initialize'`) unless a user-picked CLI is too old for it.
// No CLI, no network: the version runner is injected, the sidecar runs on
// test-fixtures/mock-sdk.mjs (scenario `echo`), and the real SDK only builds the
// command line (spawnClaudeCodeProcess starts a stand-in, not the CLI).
//
// Run: node test-run-settings.mjs   (from the sidecar/ dir)

import { spawn } from 'node:child_process'
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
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

// The options that reached the (mock) SDK for one prompt with `options`.
function initOptions(options, extraEnv = {}) {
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

// Run `fn(dir)` in a fresh temp folder, removed afterwards.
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
    for await (const _ of q) break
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
    const options = { settings: { pluginConfigs: { p: 1 }, showThinkingSummaries: true } }
    applyRunSettings(options, {})
    assert.deepEqual(options.settings, {
      pluginConfigs: { p: 1 },
      showThinkingSummaries: true,
      attribution: { commit: '', pr: '', sessionUrl: false },
      includeCoAuthoredBy: false,
    })
    const fresh = {}
    applyRunSettings(fresh, undefined)
    assert.deepEqual(fresh.settings, NO_ATTRIBUTION_SETTINGS)
  },

  'a side task (noTools) gets no attribution keys'() {
    const options = { settings: { pluginConfigs: { p: 1 } } }
    applyRunSettings(options, { noTools: true })
    assert.deepEqual(options, { settings: { pluginConfigs: { p: 1 } } })
    const bare = {}
    applyRunSettings(bare, { noTools: true })
    assert.deepEqual(bare, {})
  },

  async 'a run in a managed AGENTS.md folder keeps every setting and sends them at initialize'() {
    await inTempDir('run-settings-agents-md-', async (dir) => {
      writeFileSync(join(dir, 'AGENTS.md'), MANAGED_AGENTS_MD)
      const options = await initOptions({ permissionMode: 'default', cwd: dir, model: 'claude-opus-5-5' })
      assert.deepEqual(options.settings, { pluginConfigs: AGENTS_MD_SWITCH, showThinkingSummaries: true, ...NO_ATTRIBUTION })
      assert.equal(options.settingsDelivery, 'initialize')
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
