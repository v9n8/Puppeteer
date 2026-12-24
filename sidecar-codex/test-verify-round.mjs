// Verify before done on Codex (verify-round.mjs), without a codex: which items
// count as an edit or a check, how a shell-wrapped command is read, and when
// the per-turn state holds a result and starts the one verify round. Plus the
// parity of the check / write patterns with the Claude sidecar's (one rule for
// both engines; the two verify-patterns.mjs files are twins).
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { addUsage, itemEffect, shellScript, verifyRound } from './verify-round.mjs'
import * as codexPatterns from './verify-patterns.mjs'
import * as claudePatterns from '../sidecar/verify-patterns.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const failures = []
const expect = (name, actual, wanted) => {
  if (JSON.stringify(actual) !== JSON.stringify(wanted)) failures.push(`${name}: got ${JSON.stringify(actual)}, want ${JSON.stringify(wanted)}`)
}

// 1. Parity: same bytes, same reminder, same patterns.
const twin = (dir) => readFileSync(join(here, '..', dir, 'verify-patterns.mjs'), 'utf8')
expect('twin files are byte-identical', twin('sidecar-codex') === twin('sidecar'), true)
expect('VERIFY_REASON', codexPatterns.VERIFY_REASON, claudePatterns.VERIFY_REASON)
for (const list of ['CHECK_COMMANDS', 'WRITE_COMMANDS']) {
  const show = (m) => m[list].map((re) => `${re.source}/${re.flags}`)
  expect(list, show(codexPatterns), show(claudePatterns))
}

// 2. shellScript: one outer shell wrapper removed, the script unquoted.
expect('plain', shellScript('pnpm test'), 'pnpm test')
expect('zsh -lc quoted', shellScript("/bin/zsh -lc 'pnpm test'"), 'pnpm test')
expect('bash -c double-quoted', shellScript('bash -c "make test && echo \\"ok\\""'), 'make test && echo "ok"')
expect('shlex quote inside', shellScript(`/bin/bash -lc 'echo '"'"'x'"'"' > a.txt'`), "echo 'x' > a.txt")
expect('backslash quote inside', shellScript(`sh -c 'echo '\\''x'\\'''`), "echo 'x'")
expect('bare script', shellScript('sh -c ls'), 'ls')
expect('not a shell', shellScript("python -c 'print(1)'"), "python -c 'print(1)'")
expect('argv wrapped', shellScript(['/bin/zsh', '-lc', 'cargo test']), 'cargo test')
expect('argv plain', shellScript(['git', 'status']), 'git status')
expect('unterminated quote kept', shellScript("zsh -lc 'pnpm test"), "'pnpm test")

// 3. itemEffect.
const cmd = (command, status = 'completed', exitCode = 0) => ({ type: 'commandExecution', id: 'c', command, status, exitCode })
const file = (status) => ({ type: 'fileChange', id: 'f', changes: [{ path: 'a.txt', kind: 'update', diff: '' }], status })
expect('fileChange completed', itemEffect(file('completed')), { edited: true, checked: false })
for (const s of ['declined', 'failed', 'inProgress']) expect(`fileChange ${s}`, itemEffect(file(s)), { edited: false, checked: false })
expect('failed check still ran', itemEffect(cmd('pnpm test', 'failed', 1)), { edited: false, checked: true })
expect('declined check did not run', itemEffect(cmd('pnpm test', 'declined', null)), { edited: false, checked: false })
expect('sed -i writes', itemEffect(cmd('sed -i s/a/b/ x.txt')), { edited: true, checked: false })
expect('failed write wrote nothing', itemEffect(cmd('sed -i s/a/b/ x.txt', 'failed', 1)), { edited: false, checked: false })
expect('completed write with exit 2', itemEffect(cmd('touch a', 'completed', 2)), { edited: false, checked: false })
expect('write with no exit code', itemEffect(cmd('touch a', 'completed', null)), { edited: true, checked: false })
expect('wrapped redirect writes', itemEffect(cmd("/bin/zsh -lc 'echo x > a.txt'")), { edited: true, checked: false })
expect('wrapped make is a check', itemEffect(cmd("/bin/zsh -lc 'make test'")), { edited: false, checked: true })
expect('read only command', itemEffect(cmd("/bin/zsh -lc 'cat a.txt'")), { edited: false, checked: false })
expect('mcp tool not counted', itemEffect({ type: 'mcpToolCall', status: 'completed' }), { edited: false, checked: false })

// 4. addUsage.
const u = (input, output, read = 0) => ({ input_tokens: input, output_tokens: output, cache_creation_input_tokens: 0, cache_read_input_tokens: read })
expect('usage sum', addUsage(u(100, 10, 5), u(150, 20)), u(250, 30, 5))
expect('usage one side', addUsage(undefined, u(1, 2)), u(1, 2))
expect('usage other side', addUsage(u(1, 2), null), u(1, 2))
expect('usage none', addUsage(undefined, undefined), undefined)

// 5. verifyRound.
function harness(env = { PUPPETEER_VERIFY_ON_STOP: '1' }, noTools = false) {
  const notes = []
  const starts = []
  const v = verifyRound(env, noTools, (text, level = 'info') => notes.push({ text, level }), (text) => starts.push(text))
  return { v, notes, starts }
}
const ok = (usage) => ({ type: 'result', subtype: 'success', usage });

{ // edit, no check → held, one info line, the round starts; its end merges the usage.
  const { v, notes, starts } = harness()
  expect('user turn resets budget', v.begin(null, false), true)
  v.item(file('completed'))
  const first = ok(u(100, 10))
  expect('first round held', v.hold(first, false), true)
  expect('round started with VERIFY_REASON', starts, [codexPatterns.VERIFY_REASON])
  expect('one info line', notes.map((n) => n.level), ['info'])
  expect('verify round keeps budget', v.begin(null, true), false)
  v.item(file('completed')) // the verify round's own edit: no second round
  const second = ok(u(150, 20))
  expect('verify round emitted', v.hold(second, false), false)
  expect('summed usage', second.usage, u(250, 30))
  expect('still one round', starts.length, 1)
  // The next user turn starts clean: its own edit asks again.
  v.begin(null, false)
  v.item(file('completed'))
  expect('next turn gets its own round', v.hold(ok(), false), true)
}
{ // verify round with no usage of its own (refused): the held usage goes out.
  const { v } = harness()
  v.begin(null, false)
  v.item(file('completed'))
  v.hold(ok(u(7, 3)), false)
  const empty = ok()
  delete empty.usage
  v.hold(empty, false)
  expect('refused round keeps first usage', empty.usage, u(7, 3))
  v.refused(new Error('x'))
}
{ // Stop while the result waited: no round, the turn reads as stopped; the next user turn asks again.
  const { v, starts } = harness()
  v.begin(null, false)
  v.item(file('completed'))
  v.stop()
  const stopped = ok()
  expect('stopped: no round', [v.hold(stopped, false), starts.length, stopped.subtype, stopped.is_error], [false, 0, 'interrupted', false])
  v.begin(null, false)
  v.item(file('completed'))
  expect('next turn after a stop gets its round', [v.hold(ok(), false), starts.length], [true, 1])
}
const noRound = (name, setup, result = ok(), limitHit = false, env, noTools) => {
  const { v, starts } = harness(env, noTools)
  setup(v)
  expect(`${name}: no round`, [v.hold(result, limitHit), starts.length], [false, 0])
}
noRound('edit and check', (v) => { v.begin(null, false); v.item(file('completed')); v.item(cmd('pnpm test', 'failed', 1)) })
noRound('no edit', (v) => { v.begin(null, false); v.item(cmd('ls')) })
noRound('slash call', (v) => { v.begin({ method: 'thread/compact/start' }, false); v.item(file('completed')) })
noRound('failed turn', (v) => { v.begin(null, false); v.item(file('completed')) }, { type: 'result', subtype: 'error_during_execution' })
noRound('interrupted turn', (v) => { v.begin(null, false); v.item(file('completed')) }, { type: 'result', subtype: 'interrupted' })
noRound('budget spent', (v) => { v.begin(null, false); v.item(file('completed')) }, ok(), true)
noRound('flag unset', (v) => { v.begin(null, false); v.item(file('completed')) }, ok(), false, {})
noRound('flag not 1', (v) => { v.begin(null, false); v.item(file('completed')) }, ok(), false, { PUPPETEER_VERIFY_ON_STOP: 'true' })
noRound('tool-less', (v) => { v.begin(null, false); v.item(file('completed')) }, ok(), false, undefined, true)
{ // the refusal warning
  const { v, notes } = harness()
  v.refused({ message: 'bad input' })
  expect('refused warns', notes.map((n) => n.level), ['warn'])
  expect('refused names the error', /bad input/.test(notes[0].text), true)
}

console.log(JSON.stringify({ failures, pass: failures.length === 0 }))
process.exit(failures.length ? 1 : 0)
