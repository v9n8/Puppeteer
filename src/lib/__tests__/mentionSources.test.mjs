// Unit tests for lib/mentionSources.ts (skills and MCP servers offered by the
// composer's `@` popup, taken from the session's `system/init`).
// Run: node --test src/lib/__tests__/mentionSources.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mentionSources, composerMentionSources, matchMentionSources, sourceMatcher, MENTION_SOURCE_LIMIT } from '../mentionSources.ts'
import { splitMentions } from '../mentionSegments.ts'

const init = (skills, mcpServers) => ({ kind: 'system', model: 'm', skills, mcpServers })
const skill = (name) => ({ kind: 'skill', name })
const mcp = (name) => ({ kind: 'mcp', name })
const names = (list) => list.map((s) => s.name)

test('the newest system entry decides, skills before MCP servers', () => {
  const entries = [
    init(['old-skill'], ['old-mcp']),
    { kind: 'text', text: 'hi' },
    init(['frontend-design', 'docx'], ['puppeteer']),
    { kind: 'text', text: 'done' },
  ]
  assert.deepEqual(mentionSources(entries), [skill('frontend-design'), skill('docx'), mcp('puppeteer')])
})

test('one field alone is enough', () => {
  assert.deepEqual(mentionSources([init(undefined, ['conductor'])]), [mcp('conductor')])
  assert.deepEqual(mentionSources([init(['a'], undefined)]), [skill('a')])
})

test('no system entry gives null', () => {
  assert.equal(mentionSources([]), null)
  assert.equal(mentionSources([{ kind: 'text', text: 'hi' }]), null)
})

test('a newest system entry without the fields (Codex) gives null, not an older Claude init', () => {
  const entries = [init(['frontend-design'], ['puppeteer']), { kind: 'system', model: 'gpt-5' }]
  assert.equal(mentionSources(entries), null)
})

const LIST = [skill('frontend-design'), skill('design'), skill('anthropic-skills:docx'), skill('docx-helper'), mcp('puppeteer')]

test('fro matches frontend-design, not puppeteer', () => {
  assert.deepEqual(names(matchMentionSources(LIST, 'fro')), ['frontend-design'])
})

test('a name prefix ranks above a plain contains hit', () => {
  assert.deepEqual(names(matchMentionSources(LIST, 'design')), ['design', 'frontend-design'])
})

test('the part after the last colon counts as a prefix (plugin:skill)', () => {
  // `docx-helper` starts with the query, `anthropic-skills:docx` matches after the
  // colon; both beat a contains hit, and the name prefix comes first.
  const list = [skill('my-docx-notes'), skill('anthropic-skills:docx'), skill('docx-helper')]
  assert.deepEqual(names(matchMentionSources(list, 'docx')), ['docx-helper', 'anthropic-skills:docx', 'my-docx-notes'])
})

test('matching ignores case', () => {
  assert.deepEqual(names(matchMentionSources([skill('Frontend-Design')], 'FRO')), ['Frontend-Design'])
})

test('at most eight matches', () => {
  const many = Array.from({ length: 20 }, (_, i) => skill(`skill-${i}`))
  assert.equal(MENTION_SOURCE_LIMIT, 8)
  assert.deepEqual(names(matchMentionSources(many, 'skill')), names(many.slice(0, 8)))
})

test('an empty query gives the first eight in input order', () => {
  const many = [...Array.from({ length: 10 }, (_, i) => skill(`s${i}`)), mcp('m')]
  assert.deepEqual(names(matchMentionSources(many, '')), names(many.slice(0, 8)))
})

test('no match gives an empty list', () => {
  assert.deepEqual(matchMentionSources(LIST, 'zzz'), [])
})

test('sourceMatcher knows exact names only', () => {
  const match = sourceMatcher(LIST)
  assert.equal(match('frontend-design'), 'frontend-design')
  assert.equal(match('anthropic-skills:docx'), 'anthropic-skills:docx')
  assert.equal(match('puppeteer'), 'puppeteer')
  assert.equal(match('frontend'), null)
  assert.equal(match('Frontend-Design'), null)
})

test('a plugin:skill mention is chipped whole; a trailing colon stays outside', () => {
  const match = sourceMatcher(LIST)
  const chips = (text) => splitMentions(text, match).filter((s) => s.mention).map((s) => s.text)
  assert.deepEqual(chips('use @anthropic-skills:docx now'), ['@anthropic-skills:docx'])
  assert.deepEqual(chips('try @frontend-design: it helps'), ['@frontend-design'])
  assert.deepEqual(chips('@unknown-skill please'), [])
})

// Real init shape (claude.ai connectors): an `@` token ends at whitespace, so a
// spaced name could be neither narrowed nor chipped once inserted.
test('names with whitespace are left out', () => {
  const entries = [init(['frontend-design', 'odd skill'], ['conductor', 'puppeteer', 'claude.ai Claude Docs', 'claude.ai Slack', 'tab\tname'])]
  assert.deepEqual(mentionSources(entries), [skill('frontend-design'), mcp('conductor'), mcp('puppeteer')])
})

test('only spaced names gives an empty list, not null', () => {
  assert.deepEqual(mentionSources([init([], ['claude.ai Slack'])]), [])
})

const claudeLog = [init(['frontend-design'], ['puppeteer']), { kind: 'text', text: 'done' }]

test('the composer uses the live init once there is one', () => {
  assert.deepEqual(composerMentionSources([init(['docx'], undefined)], claudeLog), [skill('docx')])
})

test('a live Codex init gives no sources even over a Claude log', () => {
  assert.deepEqual(composerMentionSources([{ kind: 'system', model: 'gpt-5' }, { kind: 'text', text: 'hi' }], claudeLog), [])
})

test('before the live init arrives, the log on screen fills in', () => {
  assert.deepEqual(composerMentionSources([{ kind: 'user', text: 'hi' }], claudeLog), [skill('frontend-design'), mcp('puppeteer')])
  assert.deepEqual(composerMentionSources([], claudeLog), [skill('frontend-design'), mcp('puppeteer')])
})

test('no init anywhere gives an empty list', () => {
  assert.deepEqual(composerMentionSources([], []), [])
})
