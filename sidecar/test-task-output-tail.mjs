#!/usr/bin/env node
// Deterministic tests of the live Bash output tail (task-output-tail.mjs): the
// unit part drives the tail by hand over a temp dir; the wiring part runs the
// sidecar on the mock SDK (scenario `task-output`) with CLAUDE_CODE_TMPDIR set to
// a temp dir. No CLI, no network.
//
// Run: node test-task-output-tail.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import { tmpdir } from 'node:os'
import * as fsp from 'node:fs/promises'
import assert from 'node:assert/strict'
import { createTaskOutputTail, projectSegment, taskOutputRoot } from './task-output-tail.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const isWin = process.platform === 'win32'
const CWD = '/Users/me/my.repo'
const SESSION = 'sess-1'
const temps = []
const tempDir = async (prefix) => { const d = await fsp.mkdtemp(join(tmpdir(), prefix)); temps.push(d); return d }

// A tail over a fresh temp root, with timers that only record. Driven by tick().
async function harness(opts = {}) {
  const root = await tempDir('tail-test-')
  const sent = []
  const intervals = { set: 0, cleared: 0 }
  const timers = {
    setInterval: () => { intervals.set++; return { unref() {} } },
    clearInterval: () => { intervals.cleared++ },
  }
  const tail = createTaskOutputTail({ send: (m) => sent.push(m), cwd: CWD, env: {}, platform: 'linux', uid: process.getuid?.(), root, timers, ...opts })
  const dir = join(root, projectSegment(CWD), SESSION, 'tasks')
  const file = (id) => join(dir, `${id}.output`)
  const out = () => sent.filter((m) => m.type === '_puppeteer_task_output')
  const text = () => out().map((m) => m.text).join('')
  return { root, dir, file, tail, sent, out, text, intervals, async ticks(n) { for (let i = 0; i < n; i++) await tail.tick() } }
}

const started = (task_id, extra = {}) => ({ type: 'system', subtype: 'task_started', task_id, tool_use_id: `toolu_${task_id}`, task_type: 'local_bash', is_backgrounded: false, session_id: SESSION, ...extra })
const toolResult = (task_id) => ({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: `toolu_${task_id}`, content: 'x' }] } })

async function snapshot(dir) {
  const rows = []
  for (const name of await fsp.readdir(dir, { recursive: true })) {
    const st = await fsp.lstat(join(dir, name))
    rows.push([name, st.size, st.mtimeMs, st.mode])
  }
  return rows.sort()
}

const tests = {
  'root: macOS, Linux, CLAUDE_CODE_TMPDIR, Windows'() {
    assert.equal(taskOutputRoot({ TMPDIR: '/var/folders/x/T/' }, 'darwin', 501), '/tmp/claude-501')
    assert.equal(taskOutputRoot({ TMPDIR: '/scratch' }, 'linux', 1000), join('/scratch', 'claude-1000'))
    assert.equal(taskOutputRoot({}, 'linux', 1000), join(tmpdir(), 'claude-1000'))
    assert.equal(taskOutputRoot({ CLAUDE_CODE_TMPDIR: '/ct' }, 'darwin', 501), '/ct')
    assert.equal(taskOutputRoot({ CLAUDE_CODE_TMPDIR: '/ct' }, 'linux', 0), '/ct')
    assert.equal(taskOutputRoot({ CLAUDE_CODE_TMPDIR: 'C:\\ct' }, 'win32', 0), null)
    assert.equal(taskOutputRoot({}, 'win32', undefined), null)
    assert.equal(taskOutputRoot({}, 'linux', undefined), null)
    assert.equal(projectSegment('/Users/a/.dot dir/x_y'), '-Users-a--dot-dir-x-y')
  },

  async 'appended parts arrive in order, once; a big jump keeps the last 256 KB, marked skipped'() {
    const h = await harness()
    await fsp.mkdir(h.dir, { recursive: true })
    await fsp.writeFile(h.file('b1'), 'line 1\n')
    h.tail.observe(started('b1'))
    await h.ticks(2)
    await fsp.appendFile(h.file('b1'), 'prog\rline 2\n')
    await h.ticks(2)
    // A character cut between two reads comes out whole, once.
    const e = Buffer.from('é')
    await fsp.appendFile(h.file('b1'), e.subarray(0, 1))
    await h.ticks(1)
    await fsp.appendFile(h.file('b1'), e.subarray(1))
    await h.ticks(1)
    assert.equal(h.text(), 'line 1\nprog\rline 2\né')
    assert.deepEqual(h.out().map((m) => [m.task_id, m.tool_use_id, m.skipped]), [['b1', 'toolu_b1', undefined], ['b1', 'toolu_b1', undefined], ['b1', 'toolu_b1', undefined]])
    await fsp.appendFile(h.file('b1'), 'x'.repeat(300_000) + 'END')
    await h.ticks(1)
    const last = h.out().at(-1)
    assert.equal(last.skipped, true)
    assert.equal(last.text.length, 262_144)
    assert.ok(last.text.endsWith('END'))
  },

  async 'a file that never appears: 40 tries, then one debug line and nothing else'() {
    const h = await harness()
    h.tail.observe(started('nofile'))
    await h.ticks(39)
    assert.equal(h.tail.size(), 1)
    await h.ticks(5)
    assert.equal(h.tail.size(), 0)
    assert.deepEqual(h.sent.map((m) => [m.type, m.level]), [['_puppeteer_log', 'debug']])
    assert.ok(!h.sent[0].text.includes(h.root), 'no path in the log line')
    assert.equal(h.intervals.cleared, 1)
  },

  async 'agents and Windows start no tail'() {
    const h = await harness()
    await fsp.mkdir(h.dir, { recursive: true })
    await fsp.writeFile(h.file('a1'), 'transcript\n')
    h.tail.observe(started('a1', { task_type: 'local_agent' }))
    await h.ticks(2)
    assert.equal(h.tail.size(), 0)
    const win = createTaskOutputTail({ send: (m) => h.sent.push(m), cwd: CWD, env: { CLAUDE_CODE_TMPDIR: h.root }, platform: 'win32', uid: undefined, timers: { setInterval: () => assert.fail('no timer on Windows'), clearInterval() {} } })
    win.observe(started('a1'))
    await win.tick()
    assert.equal(win.size(), 0)
    assert.deepEqual(h.sent, [])
  },

  async 'unsafe ids open nothing'() {
    const opened = []
    const spy = { ...fsp, open: (...a) => { opened.push(a[0]); return fsp.open(...a) }, stat: (p) => { opened.push(p); return fsp.stat(p) }, readdir: (p) => { opened.push(p); return fsp.readdir(p) } }
    const h = await harness({ fs: spy })
    for (const bad of [started('../x'), started('a/b'), started('ok', { session_id: '../s' }), started('ok', { session_id: 7 }), started('ok2', { tool_use_id: 3 })]) h.tail.observe(bad)
    await h.ticks(3)
    assert.equal(h.tail.size(), 0)
    assert.deepEqual(opened, [])
    assert.deepEqual(h.sent, [])
  },

  async 'a symlink is not read, a regular file is'() {
    if (isWin) return
    const h = await harness()
    await fsp.mkdir(h.dir, { recursive: true })
    const secret = join(h.root, 'secret.txt')
    await fsp.writeFile(secret, 'secret\n')
    await fsp.symlink(secret, h.file('link'))
    await fsp.writeFile(h.file('plain'), 'plain\n')
    h.tail.observe(started('link'))
    h.tail.observe(started('plain'))
    await h.ticks(2)
    assert.equal(h.text(), 'plain\n')
    assert.ok(!JSON.stringify(h.sent).includes('secret\\n'))
  },

  async 'foreground: stops at its tool result, at the turn result, at close'() {
    const h = await harness()
    await fsp.mkdir(h.dir, { recursive: true })
    for (const id of ['f1', 'f2', 'f3']) await fsp.writeFile(h.file(id), `${id}\n`)
    for (const id of ['f1', 'f2', 'f3']) h.tail.observe(started(id))
    await h.ticks(1)
    h.tail.observe(toolResult('f1'))
    assert.equal(h.tail.size(), 2)
    h.tail.observe({ type: 'result', subtype: 'success' })
    assert.equal(h.tail.size(), 0)
    for (const id of ['f1', 'f2', 'f3']) await fsp.appendFile(h.file(id), 'late\n')
    await h.ticks(2)
    assert.ok(!h.text().includes('late'))
    h.tail.observe(started('f4'))
    h.tail.close()
    assert.equal(h.tail.size(), 0)
  },

  async 'background: survives its tool result and the turn result, stops at task_notification'() {
    const h = await harness()
    await fsp.mkdir(h.dir, { recursive: true })
    await fsp.writeFile(h.file('bg'), 'a\n')
    h.tail.observe(started('bg', { is_backgrounded: true }))
    await h.ticks(1)
    h.tail.observe(toolResult('bg'))
    h.tail.observe({ type: 'result', subtype: 'success' })
    await fsp.appendFile(h.file('bg'), 'b\n')
    await h.ticks(1)
    assert.equal(h.text(), 'a\nb\n')
    h.tail.observe({ type: 'system', subtype: 'task_notification', task_id: 'bg', status: 'completed' })
    await fsp.appendFile(h.file('bg'), 'c\n')
    await h.ticks(1)
    assert.equal(h.text(), 'a\nb\n')
    assert.equal(h.tail.size(), 0)
  },

  async 'read-only, and a removed or unreadable file is swallowed'() {
    const h = await harness()
    await fsp.mkdir(h.dir, { recursive: true })
    await fsp.writeFile(h.file('r1'), 'one\n')
    await fsp.writeFile(h.file('r2'), 'two\n')
    h.tail.observe(started('r1'))
    h.tail.observe(started('r2'))
    await h.ticks(2)
    const before = await snapshot(h.root)
    await h.ticks(2)
    assert.deepEqual(await snapshot(h.root), before, 'the tree is unchanged')
    await fsp.rm(h.file('r1'))
    const asRoot = process.getuid?.() === 0
    if (!isWin && !asRoot) {
      await fsp.appendFile(h.file('r2'), 'more\n')
      await fsp.chmod(h.file('r2'), 0o000)
    }
    await h.ticks(2)
    assert.equal(h.tail.size(), isWin || asRoot ? 1 : 0)
    assert.ok(!h.sent.some((m) => m.type === '_puppeteer_error'))
    assert.ok(h.sent.filter((m) => m.type === '_puppeteer_log').every((m) => m.level === 'debug'))
    if (!isWin && !asRoot) await fsp.chmod(h.file('r2'), 0o644)
  },

  async 'the 9th tail is not started; close clears the timer'() {
    const h = await harness()
    for (let i = 0; i < 9; i++) h.tail.observe(started(`t${i}`))
    assert.equal(h.tail.size(), 8)
    assert.equal(h.intervals.set, 1, 'one shared timer')
    h.tail.close()
    assert.equal(h.tail.size(), 0)
    assert.equal(h.intervals.cleared, 1)
  },

  async 'a project dir under another name is found by the fallback scan; a changed layout stays silent'() {
    const h = await harness()
    const other = join(h.root, 'Some-Other-Encoding', SESSION, 'tasks')
    await fsp.mkdir(other, { recursive: true })
    await fsp.writeFile(join(other, 'fb.output'), 'found\n')
    await fsp.writeFile(join(other, 'renamed.out'), 'nope\n')
    h.tail.observe(started('fb'))
    h.tail.observe(started('renamed'))
    await h.ticks(40)
    assert.equal(h.text(), 'found\n')
    assert.ok(!h.sent.some((m) => m.type === '_puppeteer_error'))
  },

  async 'a part that decodes larger than the read limit is cut to it, marked skipped'() {
    const h = await harness({ maxRead: 16 })
    await fsp.mkdir(h.dir, { recursive: true })
    // 124 bytes: the last 16 start one byte into a '█', which decodes to U+FFFD + 5 '█' = 18 bytes.
    await fsp.writeFile(h.file('b1'), 'aaaa' + '█'.repeat(40))
    h.tail.observe(started('b1'))
    await h.ticks(1)
    // 16 invalid bytes at the limit decode to 16 U+FFFD = 48 bytes.
    await fsp.appendFile(h.file('b1'), Buffer.alloc(16, 0xff))
    await h.ticks(1)
    const parts = h.out()
    assert.equal(parts.length, 2)
    for (const m of parts) {
      assert.ok(Buffer.byteLength(m.text, 'utf8') <= 16, `${Buffer.byteLength(m.text, 'utf8')} bytes`)
      assert.equal(m.skipped, true)
    }
    assert.equal(parts[0].text, '█'.repeat(5))
    assert.equal(parts[1].text, '\ufffd'.repeat(5))
  },

  async 'a temp root others can write to, or owned by someone else, turns the feature off'() {
    if (isWin) return
    for (const opts of [{ findTries: 2 }, { findTries: 2, uid: process.getuid() + 1 }]) {
      const h = await harness(opts)
      await fsp.mkdir(h.dir, { recursive: true })
      await fsp.writeFile(h.file('b1'), 'planted\n')
      if (!opts.uid) await fsp.chmod(h.root, 0o777)
      h.tail.observe(started('b1'))
      await h.ticks(3)
      assert.deepEqual(h.out(), [])
      assert.deepEqual(h.sent.map((m) => m.level), ['debug'])
      assert.equal(h.tail.size(), 0)
    }
  },

  // The four lines in main.mjs: a live sidecar sends the parts while the
  // command runs and none after its tool result.
  async 'wiring: the sidecar sends live output until the tool result'() {
    const root = await tempDir('tail-wire-')
    const cwd = await tempDir('tail-cwd-')
    const dir = join(root, projectSegment(cwd), 'mock-session', 'tasks')
    await fsp.mkdir(dir, { recursive: true })
    const file = join(dir, 'bmock1.output')
    await fsp.writeFile(file, 'line 1\n')
    let afterResult = false
    const messages = await runSidecar((msg, ctl) => {
      if (msg.type === '_puppeteer_ready') ctl.send({ type: 'prompt', text: 'go', options: { cwd } })
      if (msg.type === '_puppeteer_task_output' && msg.text.includes('line 1')) void fsp.appendFile(file, 'line 2\n')
      if (msg.type === 'user') { afterResult = true; void fsp.appendFile(file, 'late\n') }
      if (msg.type === 'result') setTimeout(() => ctl.closeInput(), 600)
      if (msg.type === '_puppeteer_task_output' && afterResult) msg.late = true
    }, { CLAUDE_CODE_TMPDIR: root })
    const parts = messages.filter((m) => m.type === '_puppeteer_task_output')
    if (isWin) return assert.deepEqual(parts, [])
    assert.equal(parts.map((m) => m.text).join(''), 'line 1\nline 2\n')
    assert.ok(parts.every((m) => m.task_id === 'bmock1' && m.tool_use_id === 'toolu_tail' && !m.late))
    assert.equal(messages.filter((m) => m.type === 'result').length, 1)
    assert.ok(!messages.some((m) => m.type === '_puppeteer_error'))
  },
}

function runSidecar(onMessage, extraEnv = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      { cwd: here, env: { ...process.env, MOCK_SCENARIO: 'task-output', ...extraEnv }, stdio: ['pipe', 'pipe', 'inherit'] },
    )
    const messages = []
    const ctl = {
      send: (obj) => child.stdin.write(JSON.stringify(obj) + '\n'),
      closeInput: () => child.stdin.end(),
    }
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`sidecar did not exit in time. Saw: ${messages.map((m) => m.type).join(', ')}`))
    }, 15_000)
    let buf = ''
    child.stdout.on('data', (chunk) => {
      buf += chunk.toString()
      let i
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i)
        buf = buf.slice(i + 1)
        if (!line.trim()) continue
        const msg = JSON.parse(line)
        messages.push(msg)
        onMessage(msg, ctl)
      }
    })
    child.on('exit', () => {
      clearTimeout(timer)
      resolve(messages)
    })
  })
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
for (const d of temps) await fsp.rm(d, { recursive: true, force: true })
console.log(failed ? `\n${failed} failed` : `\nall ${Object.keys(tests).length} passed`)
process.exit(failed ? 1 : 0)
