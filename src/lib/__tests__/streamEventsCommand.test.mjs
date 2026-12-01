// Unit tests for local slash commands in lib/streamEvents.ts (lib/streamUserMessage):
// a command typed in the `claude` CLI (mirrored from its transcript as a
// `<command-name>` wrapper) shows as the prompt `/name args`, like one sent from
// Puppeteer, and opens a turn; its output is a mark after it. `/compact` shows
// one line "Compacted", the hook report it prints after that folds away, and
// its output never becomes a mark without a name.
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
const { engineTurns, isMainStep } = await import('../turnModel.ts')

const line = (o) => JSON.stringify(o)
const userLine = (content, extra = {}) => line({ type: 'user', message: { role: 'user', content }, ...extra })
const stdoutLine = (text) => userLine(`<local-command-stdout>${text}</local-command-stdout>`)
const cmdLine = (name, args = '') =>
  userLine(`<command-name>${name}</command-name>\n<command-message>${name.slice(1)}</command-message>\n<command-args>${args}</command-args>`)
const boundaryLine = () => line({ type: 'system', subtype: 'compact_boundary', compact_metadata: { trigger: 'manual', pre_tokens: 1000, post_tokens: 100 } })
const summaryLine = () => userLine('This session is being continued from a previous conversation. Summary.', { isCompactSummary: true })
const toolLine = (id, name) => line({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', id, name, input: {} }] } })
const toolResultLine = (id) => userLine([{ type: 'tool_result', tool_use_id: id, content: 'ok' }])
const interruptLine = () => userLine([{ type: 'text', text: '[Request interrupted by user]' }])

const HOOK = 'PostCompact [if [ -z "${HOME-}" ]; then printf \'{}\\n\'; fi] completed successfully: {}'

const commands = (lines) => parseStreamLogWindow(lines).entries.filter((e) => e.kind === 'command')
const prompts = (entries) => entries.filter((e) => e.kind === 'user').map((e) => e.text)

test('/compact output with a hook report shows "Compacted"; the report goes to stdoutMore', () => {
  assert.deepEqual(commands([cmdLine('/compact'), stdoutLine(`Compacted ${HOOK}`)]), [
    { kind: 'command', name: '/compact', stdout: 'Compacted', stdoutMore: HOOK },
  ])
})

test('a mirrored /compact (wrapper, boundary, summary, output) is one prompt, one divider and one /compact mark', () => {
  const { entries } = parseStreamLogWindow([cmdLine('/compact'), boundaryLine(), summaryLine(), stdoutLine(`Compacted ${HOOK}`)])
  assert.deepEqual(entries.map((e) => e.kind), ['user', 'compact', 'command'])
  assert.equal(entries[0].text, '/compact')
  assert.deepEqual(entries[2], { kind: 'command', name: '/compact', stdout: 'Compacted', stdoutMore: HOOK })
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

test('a mirrored /cost is the prompt "/cost", then a nameless mark with its whole output', () => {
  const out = 'Total cost: $0.12\nTotal duration: 3m'
  const { entries } = parseStreamLogWindow([cmdLine('/cost'), stdoutLine(out)])
  assert.deepEqual(entries, [
    { kind: 'user', text: '/cost' },
    { kind: 'command', name: '', stdout: out },
  ])
})

test('a wrapper and its output in one message: the prompt comes before the mark', () => {
  const out = 'Saved 3 notes'
  const sameMessage = userLine(`<command-name>/notes</command-name>\n<command-args></command-args>\n<local-command-stdout>${out}</local-command-stdout>`)
  assert.deepEqual(parseStreamLogWindow([sameMessage]).entries, [
    { kind: 'user', text: '/notes' },
    { kind: 'command', name: '', stdout: out },
  ])
})

test('only /compact splits off "Compacted …": another command keeps that output whole', () => {
  const out = 'Compacted 3 notes into one'
  const sameMessage = userLine(`<command-name>/notes</command-name>\n<command-args></command-args>\n<local-command-stdout>${out}</local-command-stdout>`)
  assert.deepEqual(commands([sameMessage]), [{ kind: 'command', name: '', stdout: out }])
  assert.deepEqual(commands([cmdLine('/notes'), stdoutLine(out)]), [{ kind: 'command', name: '', stdout: out }])
})

test('a lone output of another command keeps the old nameless mark', () => {
  assert.deepEqual(commands([userLine('hi'), stdoutLine('Login successful')]), [
    { kind: 'command', name: '', stdout: 'Login successful' },
  ])
})

test('"Compacted" after a later prompt is a /compact mark of its own; the earlier /compact stays a prompt', () => {
  const { entries } = parseStreamLogWindow([cmdLine('/compact'), userLine('next question'), stdoutLine(`Compacted ${HOOK}`)])
  assert.deepEqual(prompts(entries), ['/compact', 'next question'])
  assert.deepEqual(commands([cmdLine('/compact'), userLine('next question'), stdoutLine(`Compacted ${HOOK}`)]), [
    { kind: 'command', name: '/compact', stdout: 'Compacted', stdoutMore: HOOK },
  ])
})

// A session typed in the `claude` CLI is mirrored from its transcript: the command
// wrapper, its output, and a skill command's body (flagged `isMeta`) are separate lines.
const skillBodyLine = (name) =>
  userLine([{ type: 'text', text: `Base directory for this skill: /home/u/.claude/skills/${name}\n\n# /${name}\n\nDo it.` }], { isMeta: true })

test('a mirrored skill command shows as the prompt "/name args" and a skill chip', () => {
  const { entries } = parseStreamLogWindow([
    userLine('<command-message>g-ba</command-message>\n<command-name>/g-ba</command-name>\n<command-args>#1327</command-args>'),
    skillBodyLine('g-ba'),
  ])
  assert.deepEqual(
    entries.map((e) => [e.kind, e.kind === 'user' ? e.text : e.source, e.label]),
    [
      ['user', '/g-ba #1327', undefined],
      ['injected', 'skill', 'g-ba'],
    ],
  )
})

test('a mirrored /clear with empty output is one prompt "/clear"', () => {
  const { entries } = parseStreamLogWindow([cmdLine('/clear'), stdoutLine('')])
  assert.deepEqual(entries, [{ kind: 'user', text: '/clear' }])
})

test('a mirrored /compact (summary, then the command and its output) shows one /compact', () => {
  const { entries } = parseStreamLogWindow([
    summaryLine(),
    cmdLine('/compact'),
    stdoutLine('Compacted (ctrl+o to see full summary)\nPostCompact [echo done] completed successfully'),
  ])
  assert.deepEqual(prompts(entries), ['/compact'])
  assert.equal(entries.filter((e) => e.kind === 'compact').length, 1)
  const cmds = entries.filter((e) => e.kind === 'command')
  assert.equal(cmds.length, 1)
  assert.equal(cmds[0].name, '/compact')
  assert.equal(cmds[0].stdout, 'Compacted')
})

test('two mirrored commands, each stopped by the user, are two turns with their own steps', () => {
  const { entries } = parseStreamLogWindow([
    cmdLine('/clear'),
    stdoutLine(''),
    cmdLine('/ba', '#1327'),
    toolLine('t1', 'Agent'),
    toolResultLine('t1'),
    interruptLine(),
    cmdLine('/g-ba', '#1327'),
    skillBodyLine('g-ba'),
    toolLine('t2', 'Read'),
    toolResultLine('t2'),
    toolLine('t3', 'Skill'),
    toolResultLine('t3'),
    skillBodyLine('g-project-profile'),
    toolLine('t4', 'Bash'),
    toolResultLine('t4'),
    interruptLine(),
  ])
  const turns = engineTurns(entries, false)
  assert.deepEqual(
    turns.map((t) => entries[t.promptAt].text),
    ['/ba #1327', '/g-ba #1327'],
  )
  const steps = (t) => entries.slice(t.from, t.to + 1).filter(isMainStep).map((e) => e.name)
  assert.deepEqual(steps(turns[0]), ['Agent'])
  assert.deepEqual(steps(turns[1]), ['Read', 'Skill', 'Bash'])
  const chips = (t) => entries.slice(t.from, t.to + 1).filter((e) => e.kind === 'injected' && e.source === 'skill').map((e) => e.label)
  assert.deepEqual(chips(turns[1]), ['g-ba', 'g-project-profile'])
})
