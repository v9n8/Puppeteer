// Unit tests for lib/windowCloseKeys.ts (Ctrl+W as "close this window"),
// lib/singleFlight.ts (one leave prompt per window) and source scans that keep
// every window close on the `close_window` command (lib/windowClose).
// Run: node --test src/lib/__tests__/windowClose.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { isCloseWindowKey } from '../windowCloseKeys.ts'
import { singleFlight } from '../singleFlight.ts'

const ev = (o) => ({
  code: 'KeyW', ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, repeat: false, defaultPrevented: false, ...o,
})

test('isCloseWindowKey: Ctrl+W on Windows and Linux only', () => {
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true }), 'windows'), true)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true }), 'linux'), true)
  // macOS has the native ⌘W Close Window item: no webview handler there.
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true }), 'macos'), false)
  assert.equal(isCloseWindowKey(ev({ metaKey: true }), 'macos'), false)
  assert.equal(isCloseWindowKey(ev({ metaKey: true }), 'windows'), false)
})

test('isCloseWindowKey: other chords, held keys and handled keys do not close', () => {
  assert.equal(isCloseWindowKey(ev({}), 'windows'), false)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true, shiftKey: true }), 'windows'), false)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true, altKey: true }), 'linux'), false)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true, metaKey: true }), 'linux'), false)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true, repeat: true }), 'windows'), false)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true, defaultPrevented: true }), 'windows'), false)
  assert.equal(isCloseWindowKey(ev({ ctrlKey: true, code: 'KeyQ' }), 'windows'), false)
})

function deferred() {
  let resolve, reject
  const promise = new Promise((res, rej) => { resolve = res; reject = rej })
  return { promise, resolve, reject }
}

test('singleFlight: a check during an open prompt shares its answer', async () => {
  // A quit re-asked (or ⌘Q after ⌘W) while the prompt is open must not open a
  // second prompt, whose replacing the first would settle the first as "no".
  const prompts = []
  const ask = singleFlight(() => {
    const d = deferred()
    prompts.push(d)
    return d.promise
  })
  const first = ask()
  const second = ask()
  assert.equal(prompts.length, 1)
  prompts[0].resolve(true)
  assert.deepEqual(await Promise.all([first, second]), [true, true])
  // Settled: the next check asks again.
  const third = ask()
  assert.equal(prompts.length, 2)
  prompts[1].resolve(false)
  assert.equal(await third, false)
})

test('singleFlight: a failed run is cleared, the next call runs again', async () => {
  let runs = 0
  const ask = singleFlight(async () => {
    runs += 1
    if (runs === 1) throw new Error('boom')
    return true
  })
  await assert.rejects(ask(), /boom/)
  assert.equal(await ask(), true)
  assert.equal(runs, 2)
})

const SRC = new URL('../../', import.meta.url).pathname

function sourceFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) return name === '__tests__' ? [] : sourceFiles(path)
    return /\.(ts|vue)$/.test(name) ? [path] : []
  })
}

test('src/: no Tauri window close() or onCloseRequested outside windowClose.ts', () => {
  const offenders = []
  for (const file of sourceFiles(SRC)) {
    if (file.endsWith('lib/windowClose.ts')) continue
    readFileSync(file, 'utf8').split('\n').forEach((line, i) => {
      if (/onCloseRequested/.test(line)) offenders.push(`${file}:${i + 1}`)
      // Non-window closers: sockets, relay client, mux host, connection, stores.
      if (/(getCurrentWindow|getCurrentWebviewWindow|getByLabel)\(.*\)\??\.close\(/.test(line)) offenders.push(`${file}:${i + 1}`)
      if (/\b(win|w|existing)\.close\(/.test(line)) offenders.push(`${file}:${i + 1}`)
    })
  }
  assert.deepEqual(offenders, [])
})

test('ipc/core.ts: the window commands run on this machine, also from a remote window', () => {
  const core = readFileSync(join(SRC, 'lib/ipc/core.ts'), 'utf8')
  const seat = core.slice(core.indexOf('SEAT_LOCAL_COMMANDS = new Set(['), core.indexOf(']', core.indexOf('SEAT_LOCAL_COMMANDS = new Set([')))
  for (const cmd of ['close_window', 'set_close_guard', 'resolve_leave_check']) assert.ok(seat.includes(`'${cmd}'`), cmd)
})

test('the close contract names match the Rust side, and Rust keeps the commands local-only', () => {
  const ts = readFileSync(join(SRC, 'lib/windowClose.ts'), 'utf8')
  const rust = (p) => readFileSync(join(SRC, '../src-tauri/src', p), 'utf8')
  const commands = rust('lifecycle/commands.rs')
  const guard = rust('remote/guard.rs')
  const start = guard.indexOf('const LOCAL_ONLY_COMMANDS')
  const localOnly = guard.slice(start, guard.indexOf('];', start))
  for (const name of ['close_window', 'set_close_guard', 'resolve_leave_check']) {
    assert.ok(ts.includes(`'${name}'`), `windowClose.ts: ${name}`)
    assert.match(commands, new RegExp(`pub fn ${name}\\(`), `commands.rs: ${name}`)
    assert.ok(localOnly.includes(`"${name}"`), `LOCAL_ONLY_COMMANDS: ${name}`)
  }
  assert.ok(ts.includes(`WINDOW_LEAVE_CHECK_EVENT = 'window:leave-check'`))
  assert.ok(rust('lifecycle/mod.rs').includes('LEAVE_CHECK_EVENT: &str = "window:leave-check"'))
  // Argument and payload keys: a renamed Rust parameter rejects every call.
  assert.ok(ts.includes('CLOSE_WINDOW_COMMAND, { label }'), 'close_window { label }')
  assert.match(commands, /pub fn close_window\([^)]*\blabel: Option<String>/, 'commands.rs: label')
  assert.ok(ts.includes('SET_CLOSE_GUARD_COMMAND, { on: true }'), 'set_close_guard { on }')
  assert.match(commands, /pub fn set_close_guard\([^)]*\bon: bool/, 'commands.rs: on')
  assert.ok(ts.includes('RESOLVE_LEAVE_CHECK_COMMAND, { ok }'), 'resolve_leave_check { ok }')
  assert.match(commands, /pub fn resolve_leave_check\([^)]*\bok: bool/, 'commands.rs: ok')
  assert.ok(ts.includes('e.payload?.purpose'), 'payload.purpose')
  assert.match(rust('lifecycle/mod.rs'), /struct LeaveCheck \{[^}]*\bpurpose:/, 'mod.rs: LeaveCheck.purpose')
})
