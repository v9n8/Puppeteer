// Unit tests for lib/worktreeScripts.ts (project worktree setup / cleanup commands).
// Run: node --test src/lib/__tests__/worktreeScripts.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  DEFAULT_TIMEOUT_S, MAX_RUNS, argsFromText, argsToText, commandPreview, fromScripts, isDirty, latestRun,
  moveScript, newScript, setupBadge, shellCharIn, toInputs, upsertRun,
} from '../worktreeScripts.ts'

const POSIX = { program: 'sh', args: ['-c'], quote: 'posix' }
const PWSH = { program: 'pwsh', args: ['-NoProfile', '-Command'], quote: 'windows' }

const run = (id, worker_id, phase, state, started_at) => ({
  id, worker_id, project_id: 'p1', phase, state, started_at, finished_at: null, summary: null, log: '/l',
})

test('a new command has the phase defaults', () => {
  const s = newScript('setup')
  assert.deepEqual([s.program, s.argsText, s.use_shell, s.timeout_s, s.ignore_error], ['', '', false, 600, false])
  assert.equal(newScript('cleanup').timeout_s, DEFAULT_TIMEOUT_S.cleanup)
  assert.equal(DEFAULT_TIMEOUT_S.cleanup, 120)
  assert.notEqual(newScript('setup').key, s.key)
})

test('shellCharIn: every shell character and control characters, nothing else', () => {
  for (const c of ['|', '&', ';', '<', '>', '`', '$', "'", '"']) assert.equal(shellCharIn(`a${c}b`), c)
  assert.equal(shellCharIn('a\nb'), '↵')
  assert.equal(shellCharIn('a\tb'), '↵')
  assert.equal(shellCharIn('pnpm'), null)
  assert.equal(shellCharIn('C:\\Program Files\\x.exe'), null)
  assert.equal(shellCharIn('--filter=@app/web'), null)
})

test('args: one per line, spaces kept, trailing empty lines dropped', () => {
  assert.deepEqual(argsFromText('install\n--filter\nmy app\n\n'), ['install', '--filter', 'my app'])
  assert.deepEqual(argsFromText('a\r\n\r\nb'), ['a', '', 'b'])
  assert.deepEqual(argsFromText(''), [])
  const args = ['a b', ' lead', 'x']
  assert.deepEqual(argsFromText(argsToText(args)), args)
})

test('commandPreview: argv quoted for the shell that reads it', () => {
  const argv = { program: 'pnpm', argsText: 'install\nmy app', use_shell: false }
  assert.equal(commandPreview(argv, POSIX), "pnpm install 'my app'")
  assert.equal(commandPreview(argv, PWSH), 'pnpm install "my app"')
  const line = { program: " echo 'hi' && make ", argsText: 'ignored', use_shell: true }
  assert.equal(commandPreview(line, POSIX), `sh -c 'echo '\\''hi'\\'' && make'`)
  assert.equal(commandPreview({ ...line, program: 'Write-Host "a b"' }, PWSH), 'pwsh -NoProfile -Command "Write-Host \\"a b\\""')
  assert.equal(commandPreview({ program: 'git', argsText: 'commit\n\n-m', use_shell: false }, POSIX), "git commit '' -m")
})

test('toInputs / fromScripts / isDirty', () => {
  const saved = [{ id: 'a', position: 0, program: 'pnpm', args: ['install'], use_shell: false, timeout_s: 600, ignore_error: false }]
  const drafts = fromScripts(saved)
  assert.equal(isDirty(drafts, saved), false)
  assert.deepEqual(toInputs(drafts), [{ program: 'pnpm', args: ['install'], use_shell: false, timeout_s: 600, ignore_error: false }])
  // Shell mode sends the line alone; a string timeout from the number input becomes a number.
  const edited = [{ ...drafts[0], program: ' pnpm i && pnpm build ', use_shell: true, timeout_s: '30' }]
  assert.deepEqual(toInputs(edited), [{ program: 'pnpm i && pnpm build', args: [], use_shell: true, timeout_s: 30, ignore_error: false }])
  assert.equal(isDirty(edited, saved), true)
  assert.equal(isDirty([], saved), true)
  assert.equal(isDirty([], []), false)
})

test('moveScript moves within bounds', () => {
  assert.deepEqual(moveScript(['a', 'b', 'c'], 0, 2), ['b', 'c', 'a'])
  assert.deepEqual(moveScript(['a', 'b', 'c'], 2, 1), ['a', 'c', 'b'])
  assert.deepEqual(moveScript(['a', 'b'], 1, 5), ['a', 'b'])
  assert.deepEqual(moveScript(['a', 'b'], 0, -1), ['a', 'b'])
  assert.deepEqual(moveScript(['a'], 3, 0), ['a'])
})

test('upsertRun: newest start first, replaced in place, capped', () => {
  let runs = []
  runs = upsertRun(runs, run('1', 'w1', 'setup', 'running', '2026-12-22T10:00:00Z'))
  runs = upsertRun(runs, run('2', 'w2', 'setup', 'running', '2026-12-22T10:05:00Z'))
  runs = upsertRun(runs, run('1', 'w1', 'setup', 'done', '2026-12-22T10:00:00Z'))
  assert.deepEqual(runs.map((r) => [r.id, r.state]), [['2', 'running'], ['1', 'done']])
  // A late list entry older than what the events brought goes behind them.
  runs = upsertRun(runs, run('0', 'w0', 'cleanup', 'done', '2026-12-22T09:00:00Z'))
  assert.deepEqual(runs.map((r) => r.id), ['2', '1', '0'])
  for (let i = 0; i < MAX_RUNS + 5; i++) runs = upsertRun(runs, run(`n${i}`, 'w', 'setup', 'done', `2026-12-23T00:00:${String(i).padStart(2, '0')}Z`))
  assert.equal(runs.length, MAX_RUNS)
  assert.equal(runs[0].id, `n${MAX_RUNS + 4}`)
})

test('latestRun picks the worker and phase', () => {
  const runs = [
    run('3', 'w1', 'cleanup', 'done', '2026-12-22T12:00:00Z'),
    run('2', 'w1', 'setup', 'failed', '2026-12-22T11:00:00Z'),
    run('1', 'w1', 'setup', 'done', '2026-12-22T10:00:00Z'),
  ]
  assert.equal(latestRun(runs, 'w1', 'setup').id, '2')
  assert.equal(latestRun(runs, 'w1', 'cleanup').id, '3')
  assert.equal(latestRun(runs, 'w2', 'setup'), null)
})

test('setupBadge: one line per state, each with the log', () => {
  assert.equal(setupBadge(null), null)
  const expected = { running: 'info', done: 'success', failed: 'destructive', timed_out: 'destructive' }
  for (const [state, tone] of Object.entries(expected)) {
    assert.deepEqual(setupBadge(run('1', 'w', 'setup', state, 't')), {
      state, tone, labelKey: `conductor.setup.${state}`, canViewLog: true,
    })
  }
})
