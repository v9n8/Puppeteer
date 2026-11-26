// Unit tests for local slash commands in lib/streamEvents.ts (the `command`
// entry built by lib/streamUserMessage): `/compact` shows one line
// "Compacted", the hook report it prints after that folds away, and its
// output never becomes a mark without a name.
// Run: node --test src/lib/__tests__/streamEventsCommand.test.mjs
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

const line = (o) => JSON.stringify(o)
const userLine = (content, extra = {}) => line({ type: 'user', message: { role: 'user', content }, ...extra })
const stdoutLine = (text) => userLine(`<local-command-stdout>${text}</local-command-stdout>`)
const cmdLine = (name, args = '') =>
  userLine(`<command-name>${name}</command-name>\n<command-message>${name.slice(1)}</command-message>\n<command-args>${args}</command-args>`)
const boundaryLine = () => line({ type: 'system', subtype: 'compact_boundary', compact_metadata: { trigger: 'manual', pre_tokens: 1000, post_tokens: 100 } })
const summaryLine = () => userLine('This session is being continued from a previous conversation. Summary.', { isCompactSummary: true })

const HOOK = 'PostCompact [if [ -z "${HOME-}" ]; then printf \'{}\\n\'; fi] completed successfully: {}'

const commands = (lines) => parseStreamLogWindow(lines).entries.filter((e) => e.kind === 'command')

test('/compact output with a hook report shows "Compacted"; the report goes to stdoutMore', () => {
  assert.deepEqual(commands([cmdLine('/compact'), stdoutLine(`Compacted ${HOOK}`)]), [
    { kind: 'command', name: '/compact', stdout: 'Compacted', stdoutMore: HOOK },
  ])
})

test('/compact output after the boundary and summary goes to the /compact command, not a nameless mark', () => {
  const cmds = commands([cmdLine('/compact'), boundaryLine(), summaryLine(), stdoutLine(`Compacted ${HOOK}`)])
  assert.deepEqual(cmds, [{ kind: 'command', name: '/compact', stdout: 'Compacted', stdoutMore: HOOK }])
})

test('/compact typed as a prompt (no command message): its output is a named /compact mark', () => {
  const { entries } = parseStreamLogWindow([
    line({ type: 'user', message: { role: 'user', content: '/compact' }, turn: 7 }),
    boundaryLine(),
    summaryLine(),
    stdoutLine(`Compacted ${HOOK}`),
  ])
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'compact', 'command'])
  assert.deepEqual(entries[2], { kind: 'command', name: '/compact', stdout: 'Compacted', stdoutMore: HOOK })
})

test('plain "Compacted" stays as it is', () => {
  assert.deepEqual(commands([cmdLine('/compact'), stdoutLine('Compacted')]), [
    { kind: 'command', name: '/compact', stdout: 'Compacted' },
  ])
})

test('another command keeps its whole output', () => {
  const out = 'Total cost: $0.12\nTotal duration: 3m'
  assert.deepEqual(commands([cmdLine('/cost'), stdoutLine(out)]), [{ kind: 'command', name: '/cost', stdout: out }])
})

test('only /compact splits off "Compacted …": another command keeps that output whole', () => {
  const out = 'Compacted 3 notes into one'
  const sameMessage = userLine(`<command-name>/notes</command-name>\n<command-args></command-args>\n<local-command-stdout>${out}</local-command-stdout>`)
  assert.deepEqual(commands([sameMessage]), [{ kind: 'command', name: '/notes', stdout: out }])
  assert.deepEqual(commands([cmdLine('/notes'), stdoutLine(out)]), [{ kind: 'command', name: '/notes', stdout: out }])
})

test('a lone output of another command keeps the old nameless mark', () => {
  assert.deepEqual(commands([userLine('hi'), stdoutLine('Login successful')]), [
    { kind: 'command', name: '', stdout: 'Login successful' },
  ])
})

test('the look-back for /compact stops at the prompt', () => {
  const cmds = commands([cmdLine('/compact'), userLine('next question'), stdoutLine(`Compacted ${HOOK}`)])
  assert.equal(cmds.length, 2)
  assert.deepEqual(cmds[0], { kind: 'command', name: '/compact' })
  assert.equal(cmds[1].name, '/compact', 'a Compacted output still gets the name')
})
