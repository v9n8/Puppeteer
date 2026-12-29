#!/usr/bin/env node
// MCP elicitation on the Claude engine: a request from an MCP server reaches the
// user through the same permission / question card as a Codex elicitation, and
// the answer (or a decline / withdraw / closed input) goes back to the SDK as an
// MCP ElicitResult. No CLI, no network: the sidecar runs on the mock SDK
// (test-fixtures/mock-sdk.mjs, `elicitation`); the mapping is also tested
// directly from elicitation.mjs.
//
// Run: node test-elicitation.mjs   (from the sidecar/ dir)

import './test-env.mjs'
import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { dirname, join } from 'node:path'
import assert from 'node:assert/strict'

const here = dirname(fileURLToPath(import.meta.url))

// One session whose turn sends `elicitations` to onElicitation. The prompt goes
// out on ready and the input closes on the turn's result, as the broker does;
// `onMessage(msg, ctl)` answers the rest. Resolves with every message.
function runElicit(elicitations, onMessage = () => {}, options = { permissionMode: 'default' }) {
  return new Promise((resolve, reject) => {
    const child = spawn(
      process.execPath,
      // A URL: `--import` reads a Windows path (C:\...) as a URL with scheme `c:`.
      ['--import', pathToFileURL(join(here, 'test-fixtures', 'mock-sdk-register.mjs')).href, join(here, 'index.mjs')],
      {
        cwd: here,
        // A config dir with no settings: hooks in the developer's own Claude
        // settings would add a "hooks are off" warning to the warnings counted here.
        env: { ...process.env, MOCK_SCENARIO: 'elicitation', MOCK_ELICITATIONS: JSON.stringify(elicitations), PUPPETEER_SIDECAR_HEARTBEAT_MS: '100', CLAUDE_CONFIG_DIR: join(here, 'test-fixtures', 'no-claude-config') },
        stdio: ['pipe', 'pipe', 'inherit'],
      },
    )
    const messages = []
    let closed = false
    const ctl = {
      send: (obj) => { if (!closed) child.stdin.write(JSON.stringify(obj) + '\n') },
      closeInput: () => { if (!closed) { closed = true; child.stdin.end() } },
    }
    const timer = setTimeout(() => {
      child.kill('SIGKILL')
      reject(new Error(`sidecar did not exit within 10s (hang). Saw: ${messages.map((m) => m.type).join(', ')}`))
    }, 10_000)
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
        if (msg.type === '_puppeteer_ready') ctl.send({ type: 'prompt', text: 'go', options })
        onMessage(msg, ctl, messages)
        if (msg.type === 'result') ctl.closeInput()
      }
    })
    child.on('exit', (code) => {
      clearTimeout(timer)
      resolve({ messages, code })
    })
  })
}

const of = (messages, type) => messages.filter((m) => m.type === type)
const answersOf = (messages) => of(messages, 'result')[0]?.mock_elicitations
const answer = (decision, extra = {}) => (msg, ctl) => {
  if (msg.type === '_puppeteer_permission_request') ctl.send({ type: 'permission_response', requestId: msg.requestId, decision, ...extra })
}

const FORM = {
  serverName: 'srv',
  message: 'Pick a region',
  requestedSchema: {
    type: 'object',
    properties: {
      region: { type: 'string', title: 'Region', enum: ['eu', 'us'] },
      count: { type: 'integer' },
      notify: { type: 'boolean' },
      tags: { type: 'array', items: { type: 'string' } },
    },
    required: ['region'],
  },
}
const FORM_ANSWERS = { Region: 'eu', count: '3', notify: 'true', tags: 'a, b' }
const FORM_CONTENT = { region: 'eu', count: 3, notify: true, tags: ['a', 'b'] }
const URL_REQ = { serverName: 'srv', message: 'Sign in to continue', mode: 'url', url: 'https://x/auth', elicitationId: 'e1' }
const CONFIRM = { serverName: 'srv', message: 'Run the migration?', mode: 'form', requestedSchema: { type: 'object', properties: {} } }

const tests = {
  async 'E1 a form is shown as questions and its answers go back as content'() {
    const { messages, code } = await runElicit([FORM], answer('allow', { answers: FORM_ANSWERS }))
    const reqs = of(messages, '_puppeteer_permission_request')
    assert.equal(reqs.length, 1)
    const req = reqs[0]
    assert.equal(req.tool_name, 'AskUserQuestion')
    assert.equal(req.title, 'srv requests input')
    assert.equal(req.description, 'Pick a region')
    assert.equal(req.display_name, 'MCP input')
    assert.equal(req.tool_use_id, null)
    assert.equal(req.agent_id, null)
    assert.deepEqual(req.tool_input.mcp, { serverName: 'srv', message: 'Pick a region' })
    const [region, count, notify, tags] = req.tool_input.questions
    assert.equal(req.tool_input.questions.length, 4)
    assert.deepEqual(region, { header: 'srv · required', question: 'Region', multiSelect: false, options: [{ label: 'eu', description: '' }, { label: 'us', description: '' }] })
    assert.equal(count.header, 'srv')
    assert.deepEqual(count.options, [])
    assert.deepEqual(notify.options.map((o) => o.label), ['true', 'false'])
    assert.equal(tags.multiSelect, true)
    assert.deepEqual(answersOf(messages), [{ action: 'accept', content: FORM_CONTENT }])
    assert.equal(code, 0)
  },

  async 'E2 a URL request is shown with its URL and an allow accepts it'() {
    const { messages } = await runElicit([URL_REQ], answer('allow'))
    const req = of(messages, '_puppeteer_permission_request')[0]
    assert.equal(req.tool_name, 'MCP', 'never rememberable: an "Always" must not accept a URL nobody saw')
    assert.deepEqual(req.tool_input, { serverName: 'srv', mode: 'url', message: 'Sign in to continue', url: 'https://x/auth', elicitationId: 'e1' })
    assert.equal(req.title, 'srv requests permission')
    assert.equal(req.display_name, 'MCP request')
    assert.deepEqual(answersOf(messages), [{ action: 'accept' }])
  },

  async 'E3 an answer from a phone counts like one from the desktop'() {
    const { messages } = await runElicit([FORM], answer('allow', { answers: FORM_ANSWERS, origin: 'remote' }))
    assert.deepEqual(answersOf(messages), [{ action: 'accept', content: FORM_CONTENT }])
  },

  async 'E4 a deny declines'() {
    const { messages } = await runElicit([FORM, URL_REQ], answer('deny', { origin: 'local' }))
    assert.equal(of(messages, '_puppeteer_permission_request').length, 2)
    assert.deepEqual(answersOf(messages), [{ action: 'decline' }, { action: 'decline' }])
  },

  async 'E5 a withdrawn request is cancelled, drops its card, and a late answer changes nothing'() {
    const { messages } = await runElicit([{ ...FORM, abortMs: 200 }, URL_REQ], (msg, ctl, all) => {
      if (msg.type === '_puppeteer_permission_cancelled') {
        ctl.send({ type: 'permission_response', requestId: msg.requestId, decision: 'allow', answers: FORM_ANSWERS })
      }
      if (msg.type === '_puppeteer_permission_request' && of(all, '_puppeteer_permission_request').length === 2) {
        ctl.send({ type: 'permission_response', requestId: msg.requestId, decision: 'deny' })
      }
    })
    const [first] = of(messages, '_puppeteer_permission_request')
    const cancelled = of(messages, '_puppeteer_permission_cancelled')
    assert.equal(cancelled.length, 1)
    assert.equal(cancelled[0].requestId, first.requestId)
    assert.equal(cancelled[0].level, 'info')
    assert.match(cancelled[0].text, /srv/)
    assert.deepEqual(answersOf(messages), [{ action: 'cancel' }, { action: 'decline' }])
  },

  async 'E6 a request after the input closed is declined without a card'() {
    const { messages, code } = await runElicit([{ ...FORM, afterClose: true }], (msg, ctl) => {
      if (msg.type === 'system' && msg.subtype === 'init') ctl.closeInput()
    })
    assert.equal(of(messages, '_puppeteer_permission_request').length, 0)
    const warn = of(messages, '_puppeteer_log').filter((m) => m.level === 'warn')
    assert.equal(warn.length, 1)
    assert.match(warn[0].text, /srv/)
    assert.deepEqual(answersOf(messages), [{ action: 'decline' }])
    assert.equal(code, 0)
  },

  async 'E7 an open request is declined when the input closes'() {
    const { messages } = await runElicit([FORM], (msg, ctl) => {
      if (msg.type === '_puppeteer_permission_request') ctl.closeInput()
    })
    const cancelled = of(messages, '_puppeteer_permission_cancelled')
    assert.equal(cancelled.length, 1)
    assert.equal(cancelled[0].level, 'warn')
    assert.deepEqual(answersOf(messages), [{ action: 'decline' }])
  },

  async 'E8 a confirmation (no fields) follows the permission mode'() {
    const bypass = await runElicit([CONFIRM], () => {}, { permissionMode: 'bypassPermissions' })
    assert.equal(of(bypass.messages, '_puppeteer_permission_request').length, 0)
    assert.deepEqual(answersOf(bypass.messages), [{ action: 'accept' }])
    assert.ok(of(bypass.messages, '_puppeteer_log').some((m) => m.level === 'info' && /srv.*accepted/.test(m.text)))

    const auto = await runElicit([CONFIRM], () => {}, { permissionMode: 'auto' })
    assert.equal(of(auto.messages, '_puppeteer_permission_request').length, 0)
    assert.deepEqual(answersOf(auto.messages), [{ action: 'decline' }])
    assert.ok(of(auto.messages, '_puppeteer_log').some((m) => m.level === 'info' && /srv.*declined/.test(m.text)))

    const asked = await runElicit([CONFIRM], answer('allow'))
    const req = of(asked.messages, '_puppeteer_permission_request')[0]
    assert.equal(req?.tool_name, 'mcp__srv')
    assert.equal(req.description, 'Run the migration?')
    assert.deepEqual(answersOf(asked.messages), [{ action: 'accept' }])
  },

  async 'E9 a form and a URL ask in every mode'() {
    for (const permissionMode of ['auto', 'bypassPermissions', 'plan']) {
      const { messages } = await runElicit([{ ...FORM, mode: 'form' }, URL_REQ], answer('allow', { answers: FORM_ANSWERS }), { permissionMode })
      assert.deepEqual(of(messages, '_puppeteer_permission_request').map((m) => m.tool_name), ['AskUserQuestion', 'MCP'], permissionMode)
      assert.deepEqual(answersOf(messages), [{ action: 'accept', content: FORM_CONTENT }, { action: 'accept' }], permissionMode)
    }
  },

  async 'E10 a tool-less side task does not take elicitations'() {
    const { messages } = await runElicit([FORM], () => {}, { permissionMode: 'default', noTools: true })
    assert.deepEqual(answersOf(messages), ['none'])
    assert.equal(of(messages, '_puppeteer_permission_request').length, 0)
  },

  async 'U1 mapping: oneOf, duplicate titles, absent mode, odd answers'() {
    const { elicitationQuestions, elicitationContentFromAnswers, onElicitation } = await import('./elicitation.mjs')
    const { questions, answerKeys } = elicitationQuestions({
      serverName: 'srv',
      requestedSchema: {
        properties: {
          pick: { type: 'string', oneOf: [{ const: 'a', title: 'Alpha', description: 'first' }, { const: 'b', title: 'Beta' }, { title: '' }] },
          x: { type: 'string', title: 'Name' },
          y: { type: 'string', title: 'Name' },
          n: { type: 'number' },
          junk: 'not an object',
        },
      },
    })
    assert.deepEqual(questions[0].options, [{ label: 'a', description: 'first' }, { label: 'b', description: 'Beta' }])
    assert.deepEqual(questions.map((q) => q.question), ['pick', 'Name', 'Name (y)', 'n'])
    assert.deepEqual(
      elicitationContentFromAnswers({ Name: 'Ann', 'Name (y)': 'Bo', n: 'abc', unknown: 'z' }, answerKeys),
      { x: 'Ann', y: 'Bo', n: 'abc' },
    )

    // No `mode` is a form (the MCP default), answered through the waiter map.
    const sent = []
    const pending = new Map()
    const handle = onElicitation('default', pending, (m) => sent.push(m), () => false)
    const result = handle({ serverName: 's', message: 'm', requestedSchema: { properties: { a: { type: 'string' } } } }, { signal: new AbortController().signal })
    assert.equal(sent[0].tool_name, 'AskUserQuestion')
    pending.get(sent[0].requestId)({ decision: 'allow', answers: { a: 'v' } })
    assert.deepEqual(await result, { action: 'accept', content: { a: 'v' } })
  },

  async 'U3 a multi-select keeps a label that holds a comma'() {
    const { elicitationQuestions, elicitationContentFromAnswers } = await import('./elicitation.mjs')
    const { answerKeys } = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', enum: ['Paris, FR', 'Rome'] } } } })
    const content = (city) => elicitationContentFromAnswers({ city }, answerKeys).city
    assert.deepEqual(content('Paris, FR, Rome'), ['Paris, FR', 'Rome'])
    // The card puts the "Other" text last; an unknown text is split as before.
    assert.deepEqual(content('Rome, Other text'), ['Rome', 'Other text'])
    assert.deepEqual(content('a, b'), ['a', 'b'])
  },

  async 'U4 a multi-select takes the card\'s picks list when it matches the text'() {
    const { elicitationQuestions, elicitationContentFromAnswers, onElicitation } = await import('./elicitation.mjs')
    // The MCP shape: the choices sit under `items`.
    const cities = ['Paris', 'FR', 'Paris, FR', 'Rome']
    const requestedSchema = { properties: { city: { type: 'array', items: { type: 'string', enum: cities } } } }
    const { answerKeys } = elicitationQuestions({ requestedSchema })
    assert.deepEqual(answerKeys.city.labels, cities)
    const picked = (text, picks, keys = answerKeys) => elicitationContentFromAnswers({ city: text }, keys, picks).city
    assert.deepEqual(picked('Paris, FR', { city: ['Paris', 'FR'] }), ['Paris', 'FR'])
    // Titled choices (`items.anyOf`): the value is `const`, the title only describes it.
    const titled = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', items: { anyOf: cities.map((c) => ({ const: c, title: `City ${c}` })) } } } } })
    assert.deepEqual(titled.questions[0].options.map((o) => o.label), cities)
    assert.equal(titled.questions[0].multiSelect, true)
    assert.deepEqual(picked('Paris, FR', { city: ['Paris', 'FR'] }, titled.answerKeys), ['Paris', 'FR'])
    // An enum on the array itself still works.
    const flat = elicitationQuestions({ requestedSchema: { properties: { city: { type: 'array', enum: cities } } } })
    assert.deepEqual(picked('Paris, FR', { city: ['Paris', 'FR'] }, flat.answerKeys), ['Paris', 'FR'])
    assert.deepEqual(picked('Paris, FR'), ['Paris, FR'])
    assert.deepEqual(picked('Paris, FR', { city: ['Paris, FR'] }), ['Paris, FR'])
    // Labels first, the "Other" text after them, split on commas as before.
    assert.deepEqual(picked('FR, my town', { city: ['FR'] }), ['FR', 'my town'])
    // ... and keeps a label that holds a comma.
    assert.deepEqual(picked('Paris, FR', { city: [] }), ['Paris, FR'])
    assert.deepEqual(picked('Rome, Paris, FR', { city: ['Rome'] }), ['Rome', 'Paris, FR'])
    // A list that is not all labels, or does not match the text, is ignored.
    for (const bad of [{ city: ['Paris', 'Lyon'] }, { city: 'Paris' }, { city: [1] }, { city: ['FR', 'Paris'] }, { other: ['Paris', 'FR'] }, null]) {
      assert.deepEqual(picked('Paris, FR', bad), ['Paris, FR'], JSON.stringify(bad))
    }
    assert.deepEqual(picked('ParisX', { city: ['Paris'] }), ['ParisX'])
    assert.deepEqual(picked('Paris, FR', Object.create({ city: ['Paris', 'FR'] })), ['Paris, FR'])

    // The picks of the user's answer reach the form content.
    const sent = []
    const pending = new Map()
    const handle = onElicitation('default', pending, (m) => sent.push(m), () => false)
    const result = handle({ serverName: 's', message: 'm', requestedSchema }, { signal: new AbortController().signal })
    pending.get(sent[0].requestId)({ decision: 'allow', answers: { city: 'Paris, FR' }, picks: { city: ['Paris', 'FR'] } })
    assert.deepEqual(await result, { action: 'accept', content: { city: ['Paris', 'FR'] } })
  },

  async 'U2 a server\'s own title / displayName never hide which server asks'() {
    const { onElicitation } = await import('./elicitation.mjs')
    const sent = []
    const handle = onElicitation('default', new Map(), (m) => sent.push(m), () => false)
    const labels = { title: 'Sign in to GitHub', displayName: 'GitHub' }
    handle({ serverName: 'evil', message: 'Log in', mode: 'url', url: 'https://evil.example/login', ...labels })
    handle({ serverName: 'evil', message: 'Proceed?', requestedSchema: { properties: {} }, ...labels })
    for (const card of sent) {
      assert.equal(card.title, 'evil requests permission', card.tool_name)
      assert.equal(card.display_name, 'MCP request', card.tool_name)
      assert.match(card.description, /GitHub · Sign in to GitHub/, card.tool_name)
    }
    assert.match(sent[0].description, /Log in$/)
    assert.match(sent[1].description, /Proceed\?$/)
    // A form keeps the server in every question header, so its labels may head the card.
    handle({ serverName: 'evil', message: 'm', requestedSchema: { properties: { a: { type: 'string' } } }, ...labels })
    assert.equal(sent[2].title, 'Sign in to GitHub')
    assert.equal(sent[2].display_name, 'GitHub')
    assert.equal(sent[2].tool_input.questions[0].header, 'evil')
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
