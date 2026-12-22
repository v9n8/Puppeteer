// Codex's async question (`request_user_input_async`): the app-server sends it
// as an `agentMessage` with `delivery: "async"` and `questions`, tagged
// `phase: "final_answer"` (codex-cli 0.179.0 schema and rollout). The sidecar
// writes one assistant text line carrying `async_question` and no phase, so it
// is never shown as the turn's answer; one it cannot read stays plain text.
// Ordinary messages keep their phase. async-question.mjs, through index.mjs.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { agentMessageMeta, asyncQuestions } from './async-question.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-async-question-'))

const T = 'fixture-thread'
const turnId = 'fixture-turn'
const completed = (item) => ({ method: 'item/completed', params: { threadId: T, turnId, item } })
const message = (id, text, extra) => ({ id, type: 'agentMessage', text, phase: null, memoryCitation: null, moderation: null, delivery: null, questions: null, ...extra })
const ask = (id, text, questions) => message(id, text, { phase: 'final_answer', delivery: 'async', questions })

const title = 'Which part of PR #1880 should I continue?'
const options = ['Review PR #1880', 'Summarise the open comments', 'Continue the implementation']

const script = [
  completed(message('a0', 'Reading the PR.', { phase: 'commentary' })),
  // As recorded: the call's message (its id is the tool call_id), then the tool output.
  completed(ask('call_b2304720a5c149419df605604a7efa40', `${title}\n- ${options.join('\n- ')}`, [{ title, options }])),
  completed({ id: 'fco_1', type: 'functionCallOutput', name: 'request_user_input_async', namespace: null, output: '{"accepted":true}' }),
  completed(ask('q2', 'Two questions', [{ title: 'Target?', options: ['main', 'dev'] }, { title: 'Tests?', options: ['yes', 'no'] }])),
  completed(ask('q3', 'Free answer?', [{ title: 'Free answer?', options: null }])),
  completed(ask('q4', 'Garbage shape', 'garbage')),
  completed(ask('q5', 'No questions', [])),
  completed(message('a9', 'Done.', { phase: 'final_answer' })),
]

const env = {
  ...process.env,
  PUPPETEER_PERMISSION_MODE: 'default',
  PUPPETEER_CODEX_PATH: join(here, 'test-fixture-app-server.mjs'),
  PUPPETEER_CODEX_KEEP_OPEN: '1',
  PUPPETEER_FIXTURE_ITEMS: JSON.stringify(script),
  PUPPETEER_FIXTURE_LOG: join(work, 'fixture.log'),
}
for (const k of ['PUPPETEER_RESUME_SESSION', 'PUPPETEER_ROLLBACK_TURNS', 'PUPPETEER_CODEX_DEVELOPER_INSTRUCTIONS', 'PUPPETEER_CODEX_SEED_FRAMING', 'PUPPETEER_CODEX_MCP', 'PUPPETEER_FIXTURE_USAGE', 'PUPPETEER_FIXTURE_RPC']) delete env[k]

const out = []
await new Promise((resolve) => {
  const child = spawn('node', [join(here, 'index.mjs')], { cwd: work, stdio: ['pipe', 'pipe', 'pipe'], env })
  let buf = ''
  child.stdout.on('data', (d) => {
    buf += d
    let nl
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1)
      try { out.push(JSON.parse(line)) } catch { continue }
      const msg = out[out.length - 1]
      if (msg.type === '_puppeteer_ready') child.stdin.write(JSON.stringify({ type: 'prompt', text: 'go' }) + '\n')
      if (msg.type === 'result') setTimeout(() => child.stdin.end(), 200)
    }
  })
  const timer = setTimeout(() => { try { child.kill('SIGKILL') } catch {} }, 10_000)
  child.on('exit', () => { clearTimeout(timer); resolve() })
})

const assistant = out.filter((m) => m.type === 'assistant').map((m) => m.message)
const byText = (text) => assistant.filter((m) => m.content[0]?.text === text)
const fields = (m) => ({ phase: m.phase, async_question: m.async_question })

// One line for the recorded call: the text as Codex wrote it, the questions in order, no phase.
const one = byText(`${title}\n- ${options.join('\n- ')}`)
assert.equal(one.length, 1)
assert.deepEqual(fields(one[0]), { phase: undefined, async_question: { questions: [{ title, options }] } })
// The tool output makes no line.
assert.equal(out.some((m) => JSON.stringify(m).includes('fco_1') || JSON.stringify(m).includes('"accepted"')), false)
// Two questions, each with its own options.
assert.deepEqual(byText('Two questions').map(fields), [{ phase: undefined, async_question: { questions: [{ title: 'Target?', options: ['main', 'dev'] }, { title: 'Tests?', options: ['yes', 'no'] }] } }])
// Not readable: plain text, no phase.
for (const text of ['Free answer?', 'Garbage shape', 'No questions']) assert.deepEqual(byText(text).map(fields), [{ phase: undefined, async_question: undefined }], text)
// No line of an async call says final_answer; ordinary messages keep their phase.
const asyncTexts = script.map((s) => s.params?.item).filter((i) => i?.delivery === 'async').map((i) => i.text)
assert.equal(assistant.some((m) => asyncTexts.includes(m.content[0]?.text) && m.phase === 'final_answer'), false)
assert.equal(byText('Reading the PR.')[0]?.phase, 'commentary')
assert.equal(byText('Done.')[0]?.phase, 'final_answer')
assert.ok(out.some((m) => m.type === 'result'), 'the turn ends')

// The module alone: labels trimmed, empties dropped, order kept; a question without options rejects the lot.
assert.deepEqual(asyncQuestions({ delivery: 'async', questions: [{ title: ' T ', options: [' a ', '', 2, 'b'] }] }), [{ title: 'T', options: ['a', 'b'] }])
assert.equal(asyncQuestions({ delivery: 'async', questions: [{ title: 'T', options: ['a'] }, { title: ' ', options: ['b'] }] }), null)
assert.equal(asyncQuestions({ delivery: 'async', questions: [{ title: 'T', options: ['a'] }, { title: 'U', options: [] }] }), null)
assert.equal(asyncQuestions({ delivery: null, questions: [{ title: 'T', options: ['a'] }] }), null)
assert.equal(asyncQuestions(null), null)
assert.deepEqual(agentMessageMeta({ phase: 'commentary' }), { phase: 'commentary' })
assert.deepEqual(agentMessageMeta({ phase: '' }), {})
assert.deepEqual(agentMessageMeta({ phase: 'final_answer', delivery: 'async', questions: null }), {})

console.log(JSON.stringify({ pass: true }))
