// Unit tests for the CLI's bash mode (`! ls`) and memory input (`# note`) in
// lib/streamEvents.ts (built by lib/streamUserMessage). The CLI writes a shell
// command as a `<bash-input>` user line, then its output as one
// `<bash-stdout>…</bash-stdout><bash-stderr>…</bash-stderr>` user line; a memory
// note as one `<user-memory-input>` line. None of the tags may show as text.
// Run: node --test src/lib/__tests__/streamEventsShellMemory.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

// streamEvents.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { parseStreamLogWindow } = await import('../streamEvents.ts')

const userLine = (content) => JSON.stringify({ type: 'user', message: { role: 'user', content } })
const inputLine = (cmd) => userLine(`<bash-input>${cmd}</bash-input>`)
const outputLine = (stdout, stderr) => userLine(`<bash-stdout>${stdout}</bash-stdout><bash-stderr>${stderr}</bash-stderr>`)
const entriesOf = (lines) => parseStreamLogWindow(lines).entries

test('a shell command and its output show as one command entry', () => {
  assert.deepEqual(entriesOf([inputLine('ls'), outputLine('a.txt\nb.txt', '')]), [
    { kind: 'command', name: '!', args: 'ls', stdout: 'a.txt\nb.txt' },
  ])
})

test('stderr shows under stdout in the same entry', () => {
  assert.deepEqual(entriesOf([inputLine('ls nope'), outputLine('', 'ls: nope: No such file or directory')]), [
    { kind: 'command', name: '!', args: 'ls nope', stdout: 'ls: nope: No such file or directory' },
  ])
  assert.deepEqual(entriesOf([inputLine('make'), outputLine('built', 'warning: x')])[0].stdout, 'built\nwarning: x')
})

test('a failed shell command (stderr only, no stdout tag) folds into its command', () => {
  assert.deepEqual(entriesOf([inputLine('false'), userLine('<bash-stderr>Command failed: exit 1</bash-stderr>')]), [
    { kind: 'command', name: '!', args: 'false', stdout: 'Command failed: exit 1' },
  ])
})

test('a shell command with no output is one command entry without output', () => {
  assert.deepEqual(entriesOf([inputLine('true'), outputLine('', '')]), [{ kind: 'command', name: '!', args: 'true' }])
})

test('a shell command sent with an image block still shows as the command', () => {
  const line = userLine([
    { type: 'image', source: { type: 'base64', media_type: 'image/png', data: 'AAAA' } },
    { type: 'text', text: '<bash-input>open shot.png</bash-input>' },
  ])
  const entries = entriesOf([line])
  assert.deepEqual(entries.find((e) => e.kind === 'command'), { kind: 'command', name: '!', args: 'open shot.png' })
  assert.ok(entries.every((e) => !(e.text ?? '').includes('<bash-')))
})

test('a memory note shows as a # entry without its tag', () => {
  assert.deepEqual(entriesOf([userLine('<user-memory-input>Always use pnpm</user-memory-input>')]), [
    { kind: 'command', name: '#', args: 'Always use pnpm' },
  ])
})

test('a prompt after a shell command stays a prompt', () => {
  const entries = entriesOf([inputLine('ls'), outputLine('a.txt', ''), userLine('what is in a.txt?')])
  assert.deepEqual(entries.map((e) => e.kind), ['command', 'user'])
  assert.equal(entries[1].text, 'what is in a.txt?')
})

test('a prompt quoting the shell or memory tags mid-text stays a prompt', () => {
  const quoted = [
    'why does <bash-input>ls</bash-input> show as a mark?',
    'the CLI writes <bash-stdout>out</bash-stdout><bash-stderr></bash-stderr> after it',
    'and a note is <user-memory-input>Always use pnpm</user-memory-input>',
  ]
  for (const text of quoted) {
    assert.deepEqual(entriesOf([userLine(text)]).map((e) => [e.kind, e.text]), [['user', text]])
    assert.deepEqual(entriesOf([userLine([{ type: 'text', text }])]).map((e) => [e.kind, e.text]), [['user', text]])
  }
})

test('a shell command after a pasted text block still shows as the command', () => {
  const line = userLine([
    { type: 'text', text: '[Pasted text #1]' },
    { type: 'text', text: '<bash-input>cat notes.md</bash-input>' },
  ])
  assert.deepEqual(entriesOf([line]).find((e) => e.kind === 'command'), { kind: 'command', name: '!', args: 'cat notes.md' })
})
