// Unit tests for lib/mcpBlocked.ts (the session's "MCP server blocked" notice).
// Run: node --test src/lib/__tests__/mcpBlocked.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { addMcpBlocked, addMcpBlockedAll, blockedFix, readMcpBlocked, readMcpSkipped, replaceMcpSkipped, skipReasonKey } from '../mcpBlocked.ts'

test('reads a report, defaulting source and reason', () => {
  assert.deepEqual(readMcpBlocked({ server: 'claude_ai_Slack', source: 'claudeai', reason: 'loaded' }), {
    server: 'claude_ai_Slack',
    source: 'claudeai',
    reason: 'loaded',
  })
  assert.deepEqual(readMcpBlocked({ server: 'x' }), { server: 'x', source: 'unknown', reason: 'call' })
  assert.deepEqual(readMcpBlocked({ server: 'x', reason: 'other' })?.reason, 'call')
})

test('drops unusable reports', () => {
  for (const raw of [null, undefined, 'x', 7, {}, { server: '' }, { server: 3 }]) {
    assert.equal(readMcpBlocked(raw), null)
    assert.deepEqual(addMcpBlocked([], raw), [])
  }
})

test('keeps one entry per server and source, counting denied calls', () => {
  let list = []
  list = addMcpBlocked(list, { server: 'claude.ai Slack', source: 'claudeai', reason: 'loaded' })
  list = addMcpBlocked(list, { server: 'claude_ai_Slack', source: 'claudeai', reason: 'call' })
  list = addMcpBlocked(list, { server: 'claude_ai_Slack', source: 'claudeai', reason: 'call' })
  list = addMcpBlocked(list, { server: 'pms', source: 'user', reason: 'call' })
  list = addMcpBlocked(list, { server: 'pms', source: 'project', reason: 'call' })
  assert.deepEqual(list, [
    { server: 'claude.ai Slack', source: 'claudeai', calls: 0 },
    { server: 'claude_ai_Slack', source: 'claudeai', calls: 2 },
    { server: 'pms', source: 'user', calls: 1 },
    { server: 'pms', source: 'project', calls: 1 },
  ])
})

test('keeps a server left out at start apart from the blocked ones', () => {
  assert.equal(readMcpBlocked({ server: 'x', source: 'puppeteer', reason: 'skipped' })?.reason, 'skipped')
  let list = []
  list = addMcpBlocked(list, { server: 'claude_ai_Slack', source: 'claudeai', reason: 'loaded' })
  list = addMcpBlocked(list, { server: 'claude_ai_Slack-global', source: 'puppeteer', reason: 'skipped' })
  // A resume reports it again: still one entry.
  list = addMcpBlocked(list, { server: 'claude_ai_Slack-global', source: 'puppeteer', reason: 'skipped' })
  assert.deepEqual(list, [
    { server: 'claude_ai_Slack', source: 'claudeai', calls: 0 },
    { server: 'claude_ai_Slack-global', source: 'puppeteer', calls: 0, skipped: true },
  ])
})

test('a listener that attached late adds the start\'s skipped servers once', () => {
  const backend = [
    { server: 'claude_ai_Slack-global', source: 'puppeteer', reason: 'skipped' },
    { server: 'pms', source: 'puppeteer', reason: 'skipped' },
  ]
  let list = addMcpBlocked([], { server: 'claude_ai_Slack', source: 'claudeai', reason: 'loaded' })
  list = addMcpBlockedAll(list, backend)
  // The same list read again (the event also arrived live) adds nothing.
  list = addMcpBlockedAll(list, backend)
  assert.deepEqual(list, [
    { server: 'claude_ai_Slack', source: 'claudeai', calls: 0 },
    { server: 'claude_ai_Slack-global', source: 'puppeteer', calls: 0, skipped: true },
    { server: 'pms', source: 'puppeteer', calls: 0, skipped: true },
  ])
  for (const raw of [null, undefined, {}, 'x', [null, 7]]) assert.deepEqual(addMcpBlockedAll([], raw), [])
})

test('the store takes the newest start\'s left-out list, from the event or read back', () => {
  const src = readFileSync(new URL('../../stores/runMcpBlocked.ts', import.meta.url), 'utf8')
  const fn = (name) => src.slice(src.indexOf(`function ${name}(`), src.indexOf('\n  }\n', src.indexOf(`function ${name}(`)))
  assert.match(fn('readSkipped'), /invoke<unknown>\('list_run_mcp_skipped', \{ runId \}\)/)
  assert.match(fn('applySkipped'), /skipped\.start <= \(skippedStart\.get\(runId\) \?\? 0\)\) return/)
  assert.match(fn('applySkipped'), /replaceMcpSkipped\(/)
  assert.match(fn('listenTo'), /`run:mcp_skipped:\$\{runId\}`/)
  assert.match(fn('listenTo'), /readSkipped\(runId\)/)
  // Dismiss keeps the start number, so the same list read again stays hidden.
  assert.doesNotMatch(fn('dismiss'), /skippedStart/)
  assert.match(fn('forget'), /skippedStart\.delete\(runId\)/)
})

test('a session shown without a live listener reads its left-out servers', () => {
  const notice = readFileSync(new URL('../../components/sessions/RunMcpBlockedNotice.vue', import.meta.url), 'utf8')
  assert.match(notice, /store\.readSkipped\(id\)/)
  assert.match(notice, /\{ immediate: true \}/)
})

test('a later start\'s left-out list replaces the earlier one', () => {
  assert.equal(readMcpSkipped(null), null)
  assert.equal(readMcpSkipped({ start: 'x', servers: [] }), null)
  assert.equal(readMcpSkipped({ start: 1 }), null)
  const first = readMcpSkipped({ start: 3, servers: [{ server: 'claude_ai_Slack-global', source: 'puppeteer', reason: 'skipped' }] })
  let list = addMcpBlocked([], { server: 'claude_ai_Slack', source: 'claudeai', reason: 'call' })
  list = replaceMcpSkipped(list, first.servers)
  assert.deepEqual(list, [
    { server: 'claude_ai_Slack', source: 'claudeai', calls: 1 },
    { server: 'claude_ai_Slack-global', source: 'puppeteer', calls: 0, skipped: true },
  ])
  // The next start passed Slack: its empty list clears the group, blocks stay.
  list = replaceMcpSkipped(list, readMcpSkipped({ start: 4, servers: [] }).servers)
  assert.deepEqual(list, [{ server: 'claude_ai_Slack', source: 'claudeai', calls: 1 }])
  // Only `skipped` reports are taken from a left-out list.
  assert.deepEqual(replaceMcpSkipped([], [{ server: 'x', source: 'puppeteer', reason: 'call' }, 7]), [])
})

test('a call denied because the CLI gave no provenance is counted and flagged', () => {
  assert.equal(readMcpBlocked({ server: 'pms', reason: 'no_provenance' })?.reason, 'no_provenance')
  let list = addMcpBlocked([], { server: 'pms', source: 'unknown', reason: 'call' })
  list = addMcpBlocked(list, { server: 'pms', source: 'unknown', reason: 'no_provenance' })
  list = addMcpBlocked(list, { server: 'pms', source: 'unknown', reason: 'no_provenance' })
  list = addMcpBlocked(list, { server: 'docs', source: 'unknown', reason: 'no_provenance' })
  assert.deepEqual(list, [
    { server: 'pms', source: 'unknown', calls: 3, noProvenance: true },
    { server: 'docs', source: 'unknown', calls: 1, noProvenance: true },
  ])
})

test('never changes the list it was given', () => {
  const list = [{ server: 'a', source: 'user', calls: 1 }]
  const next = addMcpBlocked(list, { server: 'a', source: 'user' })
  assert.deepEqual(list, [{ server: 'a', source: 'user', calls: 1 }])
  assert.equal(next[0].calls, 2)
})

test('a session dropped by the live-runs store drops its notice too', () => {
  const src = readFileSync(new URL('../../stores/liveRuns.ts', import.meta.url), 'utf8')
  const discard = src.slice(src.indexOf('function discard('), src.indexOf('\n  }\n', src.indexOf('function discard(')))
  assert.match(discard, /useRunMcpBlockedStore\(\)\.forget\(runId\)/)
})

test('blockedFix: a managed server of the same name is switched on for the project, or says what is missing', () => {
  const servers = [
    { id: 'pw', name: 'playwright', enabled: true, enabled_for_project: false },
    { id: 'off', name: 'slack', enabled: false, enabled_for_project: false },
    { id: 'on', name: 'figma', enabled: true, enabled_for_project: true },
    { id: 'prop', name: 'notion', enabled: false, enabled_for_project: false, proposed: true },
  ]
  const fix = (server, skipped) => blockedFix({ server, ...(skipped ? { skipped: true } : {}) }, servers)
  assert.deepEqual(fix('playwright'), { kind: 'enable', serverId: 'pw' })
  assert.deepEqual(fix('slack'), { kind: 'app_off', serverId: 'off' })
  assert.deepEqual(fix('figma'), { kind: 'next_session' })
  // Not managed (or only proposed, not reviewed): import it from Suggestions.
  assert.equal(fix('context7'), null)
  assert.equal(fix('notion'), null)
  // Left out at start: Puppeteer's own, nothing to offer.
  assert.equal(fix('playwright', true), null)
})

test('a left-out server keeps why: its skip reason and the command or package it names', () => {
  assert.deepEqual(readMcpBlocked({ server: 'jira', source: 'puppeteer', reason: 'skipped', skip_reason: 'command_missing', detail: 'jira-mcp' }), {
    server: 'jira',
    source: 'puppeteer',
    reason: 'skipped',
    skipReason: 'command_missing',
    detail: 'jira-mcp',
  })
  // An unknown reason or a non-text detail is dropped; a block report never takes either.
  assert.deepEqual(readMcpBlocked({ server: 'x', reason: 'skipped', skip_reason: 'nope', detail: 7 }), { server: 'x', source: 'unknown', reason: 'skipped' })
  assert.deepEqual(readMcpBlocked({ server: 'x', reason: 'call', skip_reason: 'install_failed', detail: 'p' }), { server: 'x', source: 'unknown', reason: 'call' })
  const list = replaceMcpSkipped([], [
    { server: 'jira', source: 'puppeteer', reason: 'skipped', skip_reason: 'command_missing', detail: 'jira-mcp' },
    { server: 'pw', source: 'puppeteer', reason: 'skipped', skip_reason: 'install_failed', detail: '@playwright/mcp@latest' },
    { server: 'old', source: 'puppeteer', reason: 'skipped' },
  ])
  assert.deepEqual(list, [
    { server: 'jira', source: 'puppeteer', calls: 0, skipped: true, skipReason: 'command_missing', detail: 'jira-mcp' },
    { server: 'pw', source: 'puppeteer', calls: 0, skipped: true, skipReason: 'install_failed', detail: '@playwright/mcp@latest' },
    { server: 'old', source: 'puppeteer', calls: 0, skipped: true },
  ])
})

test('skipReasonKey names the sentence for each reason', () => {
  assert.equal(skipReasonKey({ skipReason: 'command_missing', detail: 'jira-mcp' }), 'run.mcpSkipReason.command_missing')
  assert.equal(skipReasonKey({ skipReason: 'command_missing' }), 'run.mcpSkipReason.commandEmpty')
  for (const r of ['install_failed', 'engine_unsupported', 'connector_name_taken', 'connector_unavailable']) {
    assert.equal(skipReasonKey({ skipReason: r }), `run.mcpSkipReason.${r}`)
  }
  assert.equal(skipReasonKey({}), null, 'an older app sent no reason')
})

test('every skip reason sentence exists in en and vi', () => {
  for (const locale of ['en', 'vi']) {
    const run = JSON.parse(readFileSync(new URL(`../../i18n/locales/${locale}/run.json`, import.meta.url), 'utf8'))
    for (const key of ['command_missing', 'commandEmpty', 'install_failed', 'engine_unsupported', 'connector_name_taken', 'connector_unavailable']) {
      assert.equal(typeof run.mcpSkipReason?.[key], 'string', `${locale}: run.mcpSkipReason.${key}`)
    }
  }
})
