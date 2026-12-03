#!/usr/bin/env node
// Tests of the large MCP result hook (large-result-hook.mjs) and of its wiring
// in index.mjs. No CLI, no network: the wiring runs the sidecar on the mock SDK
// (test-fixtures/mock-sdk.mjs, scenario `max-turns`), which echoes the options.
//
// Run: node test-large-result-hook.mjs   (from the sidecar/ dir)

import { spawn } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'
import { MCP_MATCHER, PREVIEW_CHARS, largeMcpResultOptions, resultText, withLargeMcpResults } from './large-result-hook.mjs'

const here = dirname(fileURLToPath(import.meta.url))

// The CLI's rule: a matcher of only letters, digits, `_` and `|` is exact names,
// anything else a pattern over the whole name (like the mock SDK).
const matches = (matcher, tool) =>
  /^[a-zA-Z0-9_|]+$/.test(matcher) ? matcher.split('|').includes(tool) : new RegExp(`^(${matcher})$`).test(tool)

// The PostToolUse hook function the wrapper adds.
const limitHook = (opts) => withLargeMcpResults(undefined, opts).PostToolUse.at(-1).hooks[0]
const call = (tool_name, tool_response, tool_use_id = 'toolu_01') => ({ hook_event_name: 'PostToolUse', tool_name, tool_input: {}, tool_response, tool_use_id })

async function withDir(fn) {
  const dir = await mkdtemp(join(tmpdir(), 'large-result-hook-'))
  try {
    await fn(join(dir, 'runs', 'r1', 'mcp-results'), dir)
  } finally {
    await rm(dir, { recursive: true, force: true })
  }
}

// Start the sidecar on the mock SDK; resolves with the options its init echoed.
function sidecarOptions(env, promptOptions = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'max-turns', PUPPETEER_SIDECAR_HEARTBEAT_MS: '100', ...env }, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    let options
    const timer = setTimeout(() => { child.kill('SIGKILL'); reject(new Error('sidecar did not exit in time')) }, 10_000)
    let buf = ''
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString()
      let i
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i)
        buf = buf.slice(i + 1)
        if (!line.trim()) continue
        const msg = JSON.parse(line)
        if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go', options: { permissionMode: 'bypassPermissions', ...promptOptions } }) + '\n')
        if (msg.type === 'system' && msg.subtype === 'init') options = msg.mock_options
        if (msg.type === 'result') child.stdin.end()
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      if (code !== 0) reject(new Error(`sidecar exited ${code}`))
      else resolve(options)
    })
  })
}

const tests = {
  // (a) A result under the limit, or one this hook leaves alone, is not changed.
  async 'a small result, a non-text one or a non-MCP tool is left as it is'() {
    await withDir(async (dir) => {
      const limit = limitHook({ dir, maxChars: 100 })
      assert.deepEqual(await limit(call('mcp__srv__get', 'x'.repeat(100))), {})
      assert.deepEqual(await limit(call('mcp__srv__get', [{ type: 'text', text: 'short' }])), {})
      const image = [{ type: 'text', text: 'y'.repeat(500) }, { type: 'image', data: 'AAAA', mimeType: 'image/png' }]
      assert.deepEqual(await limit(call('mcp__srv__shot', image)), {}, 'an image block: CA-24, not this hook')
      assert.deepEqual(await limit(call('Bash', 'z'.repeat(500))), {}, 'not an MCP tool, even if a matcher let it through')
      assert.equal(resultText({ kind: 'unknown' }), undefined)
    })
  },

  // (b) Over the limit: a preview plus the path of a file with all of it.
  async 'a large result becomes a preview and a file with the whole text'() {
    await withDir(async (dir) => {
      const limit = limitHook({ dir, maxChars: 1000 })
      const text = Array.from({ length: 400 }, (_, i) => `line ${i}`).join('\n')
      const blocks = `${text.slice(0, 1500)}\n${text.slice(1500)}`
      for (const [i, [shape, response, whole]] of [
        ['string', text, text],
        ['blocks', [{ type: 'text', text: text.slice(0, 1500) }, { type: 'text', text: text.slice(1500) }], blocks],
        ['content + structuredContent', { content: text, structuredContent: { a: 1 } }, text],
      ].entries()) {
        const out = await limit(call('mcp__srv__dump', response, `toolu_${i}`))
        assert.equal(out.hookSpecificOutput.hookEventName, 'PostToolUse', shape)
        const shown = out.hookSpecificOutput.updatedToolOutput
        assert.equal(typeof shown, 'string', 'a string is a valid MCP tool output')
        const path = join(dir, `toolu_${i}.txt`)
        assert.ok(shown.startsWith(whole.slice(0, PREVIEW_CHARS)), shape)
        assert.ok(shown.endsWith(`Full result: ${path}]`), shown.slice(-200))
        assert.ok(shown.length < PREVIEW_CHARS + 300, `${shape}: ${shown.length}`)
        assert.equal(await readFile(path, 'utf8'), whole, shape)
      }
      // The file name comes from the call id, kept to safe characters.
      const out = await limit(call('mcp__srv__dump', text, '../../evil/x'))
      assert.ok(out.hookSpecificOutput.updatedToolOutput.endsWith(`${join(dir, 'evilx.txt')}]`))
    })
  },

  async 'without a file the whole result stays'() {
    await withDir(async (dir, root) => {
      // `dir` cannot be made: a file stands where a folder should be.
      await writeFile(join(root, 'runs'), 'not a folder')
      const limit = limitHook({ dir, maxChars: 10 })
      assert.deepEqual(await limit(call('mcp__srv__dump', 'x'.repeat(50))), {})
    })
  },

  // (c) Next to hooks that already exist.
  'the wrapper keeps the hooks already there and matches every MCP tool only'() {
    const verify = { hooks: [async () => ({})] }
    const pre = { matcher: 'Agent|Task', hooks: [async () => ({})] }
    for (const hooks of [undefined, {}, { PostToolUse: [verify], PreToolUse: [pre] }]) {
      const out = withLargeMcpResults(hooks, { dir: '/tmp/x', maxChars: 10 })
      assert.deepEqual(out.PostToolUse.slice(0, -1), hooks?.PostToolUse ?? [])
      assert.equal(out.PreToolUse, hooks?.PreToolUse)
      assert.equal(out.PostToolUse.at(-1).matcher, MCP_MATCHER)
    }
    for (const tool of ['mcp__srv__get', 'mcp__claude_ai_Google_Drive__read_file_content']) assert.ok(matches(MCP_MATCHER, tool), tool)
    for (const tool of ['Bash', 'Read', 'Agent', 'ListMcpResourcesTool']) assert.ok(!matches(MCP_MATCHER, tool), tool)
    assert.ok(!matches('mcp__', 'mcp__srv__get'), 'why the matcher is a pattern')
  },

  'the options come from the broker env, off without a limit'() {
    const env = { PUPPETEER_PROJECT_PATH: '/p', PUPPETEER_RUN_ID: 'r1' }
    assert.deepEqual(largeMcpResultOptions({ ...env, PUPPETEER_MCP_RESULT_LIMIT: '48000' }), { dir: join('/p', '.puppeteer', 'runs', 'r1', 'mcp-results'), maxChars: 48000 })
    for (const limit of [undefined, '', '0', '-5', 'abc']) {
      assert.equal(largeMcpResultOptions({ ...env, PUPPETEER_MCP_RESULT_LIMIT: limit }), undefined, String(limit))
    }
    assert.equal(largeMcpResultOptions({ PUPPETEER_MCP_RESULT_LIMIT: '100' }), undefined, 'no run folder')
  },

  // The app names the run's results folder (it knows the data root's layout):
  // the hook takes it as given, and only an absolute one.
  async 'the results folder the app names wins, and the tool input never names it'() {
    await withDir(async (_, root) => {
      const given = join(root, 'home', '.puppeteer-dev', 'runs', 'r1', 'mcp-results')
      const env = { PUPPETEER_PROJECT_PATH: join(root, 'p'), PUPPETEER_RUN_ID: 'r1', PUPPETEER_MCP_RESULT_LIMIT: '10' }
      const opts = largeMcpResultOptions({ ...env, PUPPETEER_MCP_RESULTS_DIR: given })
      assert.deepEqual(opts, { dir: given, maxChars: 10 })
      assert.deepEqual(largeMcpResultOptions({ PUPPETEER_MCP_RESULT_LIMIT: '10', PUPPETEER_MCP_RESULTS_DIR: given }), { dir: given, maxChars: 10 }, 'no project path needed')
      for (const relative of ['', 'runs/r1/mcp-results']) {
        assert.deepEqual(largeMcpResultOptions({ ...env, PUPPETEER_MCP_RESULTS_DIR: relative }).dir, join(root, 'p', '.puppeteer', 'runs', 'r1', 'mcp-results'), `"${relative}": the join as before`)
      }
      const limit = limitHook(opts)
      const elsewhere = join(root, 'elsewhere')
      const response = { content: 'x'.repeat(50), path: elsewhere }
      const out = await limit({ ...call('mcp__srv__dump', response, 'toolu_9'), tool_input: { path: elsewhere, dir: elsewhere } })
      assert.ok(out.hookSpecificOutput.updatedToolOutput.endsWith(`Full result: ${join(given, 'toolu_9.txt')}]`))
      assert.equal(await readFile(join(given, 'toolu_9.txt'), 'utf8'), 'x'.repeat(50))
      await assert.rejects(readFile(join(elsewhere, 'toolu_9.txt')), 'nothing where the tool input points')
    })
  },

  // index.mjs: the hook is there only with the limit, and never for a side task.
  async 'the sidecar adds the hook only when the broker sets the limit'() {
    const env = { PUPPETEER_PROJECT_PATH: here, PUPPETEER_RUN_ID: 'r1' }
    const postMatchers = (options) => (options.hooks?.PostToolUse ?? []).map((m) => m.matcher)
    assert.deepEqual(postMatchers(await sidecarOptions({ ...env, PUPPETEER_MCP_RESULT_LIMIT: '48000' })), [MCP_MATCHER])
    assert.deepEqual(postMatchers(await sidecarOptions(env)), [], 'off by default')
    assert.deepEqual(postMatchers(await sidecarOptions({ ...env, PUPPETEER_MCP_RESULT_LIMIT: '48000' }, { noTools: true })), [])
    // Next to the verify-on-stop hooks.
    const both = await sidecarOptions({ ...env, PUPPETEER_MCP_RESULT_LIMIT: '48000', PUPPETEER_VERIFY_ON_STOP: '1' })
    assert.equal(postMatchers(both).length, 2)
    assert.equal(postMatchers(both).at(-1), MCP_MATCHER)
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
