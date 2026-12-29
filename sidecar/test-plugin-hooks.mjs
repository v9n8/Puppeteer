#!/usr/bin/env node
// Deterministic tests of how hasOwnHooks (run-settings.mjs) counts an enabled
// plugin: only when it declares hooks (hooks/hooks.json, a `hooks` key in its
// plugin.json or in its marketplace entry, `hooks:` in the frontmatter of one
// of its skills or commands, or a skills / commands path of its own that is
// not followed), found through the CLI's install
// record `<config>/plugins/installed_plugins.json`. A plugin it cannot resolve
// still counts, as every enabled plugin did before. Both notices depend on it:
// the full one (the user's hooks blocked) and the partial one (their command
// hooks run).
//
// Run: node test-plugin-hooks.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { HOOKS_OFF_TEXT, HOOKS_PARTIAL_TEXT, applyRunSettings, hasOwnHooks } from './run-settings.mjs'
import { loadUserHooks } from './user-hooks.mjs'

const ID = 'p@mk'
const HOOKS = { Stop: [{ hooks: [{ type: 'command', command: 'echo p' }] }] }

function inTempDir(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'plugin-hooks-'))
  mkdirSync(join(dir, '.git'))
  try {
    return fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const writeJson = (path, value) => {
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, typeof value === 'string' ? value : JSON.stringify(value))
}

// A config folder with plugin `ID` installed and enabled in the user settings,
// declaring no hooks anywhere (a fresh folder each time); `settings` is merged
// into the user settings.
function setup(dir, settings = {}) {
  const config = join(dir, 'config')
  const installPath = join(config, 'plugins', 'cache', 'mk', 'p', '1.0.0')
  rmSync(config, { recursive: true, force: true })
  writeJson(join(config, 'settings.json'), { enabledPlugins: { [ID]: true }, ...settings })
  writeJson(join(config, 'plugins', 'installed_plugins.json'), { version: 2, plugins: { [ID]: [{ scope: 'user', installPath, version: '1.0.0' }] } })
  writeJson(join(installPath, '.claude-plugin', 'plugin.json'), { name: 'p', version: '1.0.0' })
  writeJson(join(config, 'plugins', 'marketplaces', 'mk', '.claude-plugin', 'marketplace.json'), { name: 'mk', plugins: [{ name: 'p', source: './p' }, { name: 'other', hooks: HOOKS }] })
  return { config, installPath, env: { CLAUDE_CONFIG_DIR: config } }
}

// The notices applyRunSettings sends; `userHooks` as loadUserHooks gives it, or null (blocked).
function notices(dir, env, userHooks = null) {
  const sent = []
  applyRunSettings({ cwd: dir }, {}, (m) => sent.push(m), env, userHooks)
  return sent.map((m) => m.text)
}

const tests = {
  'a hookless enabled plugin alone gives no notice, blocked or not'() {
    inTempDir((dir) => {
      const { env } = setup(dir)
      assert.equal(hasOwnHooks(dir, env), false)
      assert.deepEqual(notices(dir, env), [], 'blocking on: no full notice')
      const { env: on } = setup(dir, { hooks: HOOKS })
      assert.deepEqual(notices(dir, on, loadUserHooks(on)), [], 'blocking off, a user command hook runs: no partial notice')
    })
  },

  'a plugin with hooks/hooks.json counts'() {
    inTempDir((dir) => {
      const { env, installPath } = setup(dir, { hooks: HOOKS })
      writeJson(join(installPath, 'hooks', 'hooks.json'), { hooks: HOOKS })
      assert.equal(hasOwnHooks(dir, env), true)
      assert.deepEqual(notices(dir, env), [HOOKS_OFF_TEXT])
      assert.deepEqual(notices(dir, env, loadUserHooks(env)), [HOOKS_PARTIAL_TEXT])
    })
  },

  'a plugin whose plugin.json has a hooks key counts'() {
    inTempDir((dir) => {
      const { env, installPath } = setup(dir)
      const manifest = join(installPath, '.claude-plugin', 'plugin.json')
      for (const hooks of ['./extra-hooks.json', HOOKS, ['./a.json']]) {
        writeJson(manifest, { name: 'p', hooks })
        assert.equal(hasOwnHooks(dir, env), true, JSON.stringify(hooks))
      }
      for (const hooks of ['', {}, [], null]) {
        writeJson(manifest, { name: 'p', hooks })
        assert.equal(hasOwnHooks(dir, env), false, `empty: ${JSON.stringify(hooks)}`)
      }
    })
  },

  'a plugin whose marketplace entry has a hooks key counts'() {
    inTempDir((dir) => {
      const { config, env, installPath } = setup(dir)
      writeJson(join(config, 'plugins', 'marketplaces', 'mk', '.claude-plugin', 'marketplace.json'), { name: 'mk', plugins: [{ name: 'p', hooks: HOOKS }] })
      assert.equal(hasOwnHooks(dir, env), true, 'the marketplace folder')
      writeJson(join(config, 'plugins', 'marketplaces', 'mk', '.claude-plugin', 'marketplace.json'), { name: 'mk', plugins: [{ name: 'p' }] })
      writeJson(join(installPath, '.claude-plugin', 'marketplace.json'), { name: 'mk', plugins: [{ name: 'p', hooks: './h.json' }] })
      assert.equal(hasOwnHooks(dir, env), true, 'a marketplace manifest inside the plugin')
      writeJson(join(installPath, '.claude-plugin', 'marketplace.json'), { name: 'mk', plugins: [{ name: 'p' }] })
      assert.equal(hasOwnHooks(dir, env), false, 'neither entry has hooks')
    })
  },

  'a plugin that cannot be resolved still counts'() {
    inTempDir((dir) => {
      const { config, env, installPath } = setup(dir)
      const installed = join(config, 'plugins', 'installed_plugins.json')
      const marketplace = join(config, 'plugins', 'marketplaces', 'mk', '.claude-plugin', 'marketplace.json')
      const record = (entry) => writeJson(installed, { version: 2, plugins: { [ID]: [entry] } })
      const cases = [
        ['no install record', () => writeJson(installed, { version: 2, plugins: {} })],
        ['no installed_plugins.json', () => rmSync(installed)],
        ['an unknown version', () => writeJson(installed, { version: 3, plugins: { [ID]: [{ installPath }] } })],
        ['no installPath', () => record({ scope: 'user' })],
        ['a relative installPath', () => record({ installPath: 'cache/mk/p' })],
        ['an installPath that does not exist', () => rmSync(installPath, { recursive: true })],
        ['no entries', () => writeJson(installed, { version: 2, plugins: { [ID]: [] } })],
        ['a broken plugin.json', () => writeJson(join(installPath, '.claude-plugin', 'plugin.json'), '{nope')],
        ['a broken marketplace.json', () => writeJson(marketplace, '{nope')],
        ['no marketplace manifest', () => rmSync(marketplace)],
        ['no marketplace entry of that name', () => writeJson(marketplace, { name: 'mk', plugins: [{ name: 'other' }] })],
        ['a marketplace manifest past the size cap', () => writeJson(marketplace, { name: 'mk', plugins: [{ name: 'p' }], pad: 'x'.repeat(5 * 1024 * 1024) })],
        ['a folder in place of plugin.json', () => {
          rmSync(join(installPath, '.claude-plugin', 'plugin.json'))
          mkdirSync(join(installPath, '.claude-plugin', 'plugin.json'))
        }],
      ]
      for (const [name, change] of cases) {
        setup(dir)
        assert.equal(hasOwnHooks(dir, env), false, `${name}: hookless before`)
        change()
        assert.equal(hasOwnHooks(dir, env), true, name)
      }
      // An escaping marketplace part: its install record and the manifest it
      // would reach (`<config>/x`) are hookless, so only the name check counts it.
      setup(dir)
      writeJson(join(config, 'settings.json'), { enabledPlugins: { 'p@../../x': true } })
      writeJson(installed, { version: 2, plugins: { 'p@../../x': [{ installPath }] } })
      writeJson(join(config, 'x', '.claude-plugin', 'marketplace.json'), { name: 'x', plugins: [{ name: 'p' }] })
      assert.equal(hasOwnHooks(dir, env), true, 'a marketplace name that is a path')
    })
  },

  'a plugin skill or command with hooks frontmatter counts'() {
    inTempDir((dir) => {
      const { env, installPath } = setup(dir)
      const hooked = '---\nname: x\nhooks:\n  Stop:\n    - hooks: [{ type: command, command: echo x }]\n---\nBody\n'
      const plain = '---\nname: x\ndescription: no hooks\n---\nhooks: in the body is not frontmatter\n'
      const cases = [
        ['a skill', join('skills', 'x', 'SKILL.md')],
        ['a command', join('commands', 'x.md')],
        ['a command in a sub-folder', join('commands', 'group', 'x.md')],
      ]
      for (const [name, file] of cases) {
        setup(dir)
        writeJson(join(installPath, file), plain)
        assert.equal(hasOwnHooks(dir, env), false, `${name} without hooks`)
        writeJson(join(installPath, file), hooked)
        assert.equal(hasOwnHooks(dir, env), true, name)
        setup(dir)
        writeJson(join(installPath, file), hooked.replace('hooks:', '"hooks":'))
        assert.equal(hasOwnHooks(dir, env), true, `${name} with a quoted key`)
      }
      // Only the head of a file is read: a big file with closed frontmatter is
      // told apart, frontmatter not closed within the head counts.
      setup(dir)
      writeJson(join(installPath, 'skills', 'x', 'SKILL.md'), `${plain}${'x'.repeat(5 * 1024 * 1024)}`)
      assert.equal(hasOwnHooks(dir, env), false, 'a big skill file with hookless frontmatter')
      for (const pad of ['pad: x\n', 'pad: é\n']) {
        setup(dir)
        writeJson(join(installPath, 'commands', 'x.md'), `---\nname: x\n${pad.repeat(20000)}---\n`)
        assert.equal(hasOwnHooks(dir, env), true, `frontmatter not closed within the head: ${pad}`)
      }
      // Unclosed only counts when the head is full, and only for a file that
      // opens frontmatter at all (it is optional for a command).
      setup(dir)
      writeJson(join(installPath, 'commands', 'x.md'), '---\nname: x\n')
      assert.equal(hasOwnHooks(dir, env), false, 'a short file with frontmatter never closed')
      setup(dir)
      writeJson(join(installPath, 'commands', 'x.md'), 'x'.repeat(5 * 1024 * 1024))
      assert.equal(hasOwnHooks(dir, env), false, 'a big command file without frontmatter')
      setup(dir)
      writeJson(join(installPath, 'agents', 'x.md'), hooked)
      assert.equal(hasOwnHooks(dir, env), false, 'a plugin agent is not scanned')
    })
  },

  'a plugin with more skill or command entries than the scan cap counts'() {
    inTempDir((dir) => {
      const { env, installPath } = setup(dir)
      const plain = '---\nname: x\n---\n'
      const commands = (count, sub = '') => {
        for (let i = 0; i < count; i++) writeJson(join(installPath, 'commands', sub, `c${i}.md`), plain)
      }
      commands(100)
      assert.equal(hasOwnHooks(dir, env), false, '100 hookless commands')
      setup(dir)
      commands(1000)
      assert.equal(hasOwnHooks(dir, env), true, '1000 hookless commands')
      setup(dir)
      commands(400, 'group')
      for (let i = 0; i < 400; i++) writeJson(join(installPath, 'skills', `s${i}`, 'SKILL.md'), plain)
      assert.equal(hasOwnHooks(dir, env), true, '400 skills and 400 commands in a sub-folder')
    })
  },

  'a plugin with its own skills or commands path counts'() {
    inTempDir((dir) => {
      const { config, env, installPath } = setup(dir)
      const marketplace = join(config, 'plugins', 'marketplaces', 'mk', '.claude-plugin', 'marketplace.json')
      for (const extra of [{ skills: './more-skills' }, { commands: ['./cmd/a.md'] }, { commands: { a: { source: './a.md' } } }]) {
        setup(dir)
        writeJson(join(installPath, '.claude-plugin', 'plugin.json'), { name: 'p', ...extra })
        assert.equal(hasOwnHooks(dir, env), true, `plugin.json ${JSON.stringify(extra)}`)
        setup(dir)
        writeJson(marketplace, { name: 'mk', plugins: [{ name: 'p', ...extra }] })
        assert.equal(hasOwnHooks(dir, env), true, `marketplace entry ${JSON.stringify(extra)}`)
      }
    })
  },

  'a malformed installed_plugins.json counts every enabled plugin'() {
    inTempDir((dir) => {
      const { config, env } = setup(dir)
      for (const text of ['{nope', '[]', 'null', JSON.stringify({ version: 2, plugins: [] })]) {
        writeJson(join(config, 'plugins', 'installed_plugins.json'), text)
        assert.equal(hasOwnHooks(dir, env), true, text)
        assert.deepEqual(notices(dir, env), [HOOKS_OFF_TEXT], text)
      }
    })
  },

  'a disabled plugin is ignored, even one with hooks'() {
    inTempDir((dir) => {
      const { config, env, installPath } = setup(dir)
      writeJson(join(installPath, 'hooks', 'hooks.json'), { hooks: HOOKS })
      writeJson(join(config, 'settings.json'), { enabledPlugins: { [ID]: false, 'unknown@mk': false } })
      assert.equal(hasOwnHooks(dir, env), false)
      assert.deepEqual(notices(dir, env), [])
    })
  },

  'one hookless and one hooked plugin: the hooked one counts'() {
    inTempDir((dir) => {
      const { config, env, installPath } = setup(dir)
      const other = join(dirname(installPath), '..', '..', 'mk', 'q', '1.0.0')
      writeJson(join(other, 'hooks', 'hooks.json'), { hooks: HOOKS })
      writeJson(join(config, 'plugins', 'installed_plugins.json'), { version: 2, plugins: { [ID]: [{ installPath }], 'q@mk': [{ installPath: other }] } })
      writeJson(join(config, 'settings.json'), { enabledPlugins: { [ID]: true, 'q@mk': true } })
      assert.equal(hasOwnHooks(dir, env), true)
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
