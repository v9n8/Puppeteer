// Regression test: an MCP tool approval Codex asks for follows the permission
// mode. Bypass accepts it and Auto declines it, both without a prompt; a sign-in
// URL, a real question among the approvals, and Manual still ask the user.
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { existsSync, mkdtempSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import assert from 'node:assert/strict'
import { elicitationContentFromAnswers, elicitationQuestions } from './mcp-elicitation.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const fixture = join(here, 'test-fixture-app-server.mjs')

function runCase(mode, env, answer = { decision: 'deny' }) {
  return new Promise((resolve) => {
    const work = mkdtempSync(join(tmpdir(), 'puppeteer-codex-mcp-mode-'))
    const replyFile = join(work, 'reply')
    const childEnv = { ...process.env }
    delete childEnv.PUPPETEER_RESUME_SESSION
    const child = spawn('node', [join(here, 'index.mjs')], {
      cwd: work,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: { ...childEnv, PUPPETEER_PERMISSION_MODE: mode, PUPPETEER_CODEX_PATH: fixture, PUPPETEER_DECISION_OUT: replyFile, ...env },
    })

    let buffer = ''
    let asked = false
    let req = null
    const logs = []
    let finished = false
    const finish = () => {
      if (finished) return
      finished = true
      try { child.kill() } catch {}
      const reply = existsSync(replyFile) ? JSON.parse(readFileSync(replyFile, 'utf8')) : null
      resolve({ asked, req, reply, logs })
    }

    child.stdout.on('data', (chunk) => {
      buffer += chunk.toString()
      let newline
      while ((newline = buffer.indexOf('\n')) >= 0) {
        const line = buffer.slice(0, newline).trim()
        buffer = buffer.slice(newline + 1)
        if (!line) continue
        let message
        try { message = JSON.parse(line) } catch { continue }
        if (message.type === '_puppeteer_log') logs.push(message.text)
        if (message.type === '_puppeteer_permission_request') {
          asked = true
          req = message
          child.stdin.write(JSON.stringify({ type: 'permission_response', requestId: message.requestId, ...answer, origin: 'local' }) + '\n')
        }
        if (message.type === 'result') setTimeout(finish, 100)
      }
    })
    child.stderr.on('data', (chunk) => process.stderr.write(chunk))
    child.on('exit', finish)
    child.stdin.write(JSON.stringify({ type: 'prompt', text: 'Use the tool.' }) + '\n')
    setTimeout(finish, 10_000)
  })
}

const elicitation = { PUPPETEER_MCP_PERMISSION_KEY_TEST: '1' }
const approvalQuestion = { PUPPETEER_FIXTURE_USER_INPUT: '1', PUPPETEER_FIXTURE_APPROVAL_ONLY: '1' }

let r = await runCase('bypassPermissions', elicitation)
assert.equal(r.asked, false)
assert.equal(r.reply?.action, 'accept')
console.log('ok   bypass accepts an MCP elicitation approval without a prompt')

r = await runCase('auto', elicitation)
assert.equal(r.asked, false)
assert.equal(r.reply?.action, 'decline')
assert.ok(r.logs.some((t) => /declined: Auto mode does not ask/.test(t)))
console.log('ok   auto declines an MCP elicitation approval without a prompt')

r = await runCase('bypassPermissions', { ...elicitation, PUPPETEER_MCP_ELICITATION_MODE: 'url' })
assert.equal(r.asked, true)
// Never a standing "Always": a remembered allow of the server would accept a sign-in nobody saw.
assert.equal(r.req.once_only, true)
console.log('ok   a sign-in URL still asks in bypass, once only')

r = await runCase('default', elicitation)
assert.equal(r.asked, true)
assert.notEqual(r.req.once_only, true)
console.log('ok   manual still asks')

r = await runCase('bypassPermissions', approvalQuestion)
assert.equal(r.asked, false)
assert.deepEqual(r.reply, { answers: { 'mcp_tool_call_approval_call-1': { answers: ['Allow'] } } })
console.log('ok   bypass answers an MCP approval question with Allow')

r = await runCase('auto', approvalQuestion)
assert.equal(r.asked, false)
assert.deepEqual(r.reply, { answers: {} })
console.log('ok   auto declines an MCP approval question')

r = await runCase('bypassPermissions', { PUPPETEER_FIXTURE_USER_INPUT: '1' })
assert.equal(r.asked, true)
console.log('ok   a real question among the approvals still asks')

// The card joins a multi-select's picks with ", ": a label holding a comma comes back whole.
const { answerKeys } = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', enum: ['Paris, FR', 'Rome'] } } } })
const city = (text) => elicitationContentFromAnswers({ city: text }, answerKeys).city
assert.deepEqual(city('Paris, FR, Rome'), ['Paris, FR', 'Rome'])
assert.deepEqual(city('Rome, Other text'), ['Rome', 'Other text'])
assert.deepEqual(city('a, b'), ['a', 'b'])
console.log('ok   a multi-select keeps a label that holds a comma')

// The desktop card also sends a multi-select's picks as a list: labels that
// read as one comma label stay apart, and the "Other" text comes after them.
// A list that is not all labels, or does not match the text, is ignored.
// The MCP shape: the choices sit under `items`.
const cities = ['Paris', 'FR', 'Paris, FR', 'Rome']
const enumKeys = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', items: { type: 'string', enum: cities } } } } }).answerKeys
assert.deepEqual(enumKeys.city.labels, cities)
const picked = (text, picks, keys = enumKeys) => elicitationContentFromAnswers({ city: text }, keys, picks).city
assert.deepEqual(picked('Paris, FR', { city: ['Paris', 'FR'] }), ['Paris', 'FR'])
// Titled choices (`items.anyOf`): the value is `const`, the title only describes it.
const titled = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', items: { anyOf: cities.map((c) => ({ const: c, title: `City ${c}` })) } } } } })
assert.deepEqual(titled.questions[0].options.map((o) => o.label), cities)
assert.equal(titled.questions[0].multiSelect, true)
assert.deepEqual(picked('Paris, FR', { city: ['Paris', 'FR'] }, titled.answerKeys), ['Paris', 'FR'])
// An enum on the array itself still works.
const flatKeys = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', enum: cities } } } }).answerKeys
assert.deepEqual(picked('Paris, FR', { city: ['Paris', 'FR'] }, flatKeys), ['Paris', 'FR'])
assert.deepEqual(picked('Paris, FR'), ['Paris, FR'])
assert.deepEqual(picked('Paris, FR', { city: ['Paris, FR'] }), ['Paris, FR'])
assert.deepEqual(picked('FR, my town', { city: ['FR'] }), ['FR', 'my town'])
assert.deepEqual(picked('Paris, x, y', { city: ['Paris'] }), ['Paris', 'x', 'y'])
assert.deepEqual(picked('FR, , x', { city: ['FR'] }), ['FR', 'x'])
// The "Other" text keeps a label that holds a comma.
assert.deepEqual(picked('Paris, FR', { city: [] }), ['Paris, FR'])
assert.deepEqual(picked('Rome, Paris, FR', { city: ['Rome'] }), ['Rome', 'Paris, FR'])
for (const bad of [{ city: ['Paris', 'Lyon'] }, { city: 'Paris' }, { city: [1] }, { city: ['FR', 'Paris'] }, { other: ['Paris', 'FR'] }, null, 'x']) {
  assert.deepEqual(picked('Paris, FR', bad), ['Paris, FR'], JSON.stringify(bad))
}
assert.deepEqual(picked('ParisX', { city: ['Paris'] }), ['ParisX'])
// Only the answer's own entry counts, never one it inherits.
assert.deepEqual(picked('Paris, FR', Object.create({ city: ['Paris', 'FR'] })), ['Paris, FR'])
console.log('ok   a multi-select takes the card\'s picks list when it matches the text')

// End to end: the picks of a permission_response reach the form content.
const form = { PUPPETEER_MCP_PERMISSION_KEY_TEST: '1', PUPPETEER_MCP_ELICITATION_MODE: 'form', PUPPETEER_MCP_ELICITATION_SCHEMA: JSON.stringify({ properties: { city: { type: 'array', items: { type: 'string', enum: cities } } } }) }
r = await runCase('default', form, { decision: 'allow', answers: { city: 'Paris, FR' }, picks: { city: ['Paris', 'FR'] } })
assert.equal(r.asked, true)
assert.deepEqual(r.reply?.content, { city: ['Paris', 'FR'] })
r = await runCase('default', form, { decision: 'allow', answers: { city: 'Paris, FR' } })
assert.deepEqual(r.reply?.content, { city: ['Paris, FR'] })
console.log('ok   a form answer sends the picks list to the MCP server')
