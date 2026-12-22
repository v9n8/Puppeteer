#!/usr/bin/env node
// JSON-RPC fixture for test-framing-seed.mjs, test-rewind.mjs, test-fork.mjs,
// test-steer.mjs, test-queue.mjs, test-sandbox-policy.mjs, test-extra-roots.mjs
// and test-import-session.mjs: records thread/start, thread/resume, thread/fork,
// thread/rollback, thread/revert, externalAgentConfig/import, config/read,
// turn/start and turn/steer params to PUPPETEER_FRAMING_RPC_OUT (NDJSON). A
// turn never completes, so it stays steerable — unless
// PUPPETEER_FIXTURE_COMPLETE_MS is set: then it completes after that long
// (recorded as `turn/completed`).
// It answers like codex-cli 0.133 (thread/rollback, no thread/revert) — or,
// with PUPPETEER_FIXTURE_CODEX=head, like openai/codex@d15bf1d: no
// thread/rollback, thread/revert, and threads in the paginated history format
// (PUPPETEER_FIXTURE_HISTORY_MODE names another, `none` leaves it out).
// externalAgentConfig/import, like 0.133: the reply, then the import's
// `…/completed`, its thread recorded in $CODEX_HOME's ledger as
// `imported-thread` — PUPPETEER_FIXTURE_IMPORT changes that: `stale` (a record
// from an earlier import), `none` (no record), `silent` (no `…/completed`),
// `unknown` (no such method).
// config/read answers { config: PUPPETEER_FIXTURE_CONFIG (JSON, default {}) },
// or an error with PUPPETEER_FIXTURE_CONFIG_FAIL, or never with _CONFIG_SILENT.
// turn/start (test-plan-approval.mjs): PUPPETEER_FIXTURE_PLAN_TEXT completes a
// turn run in the plan collaboration mode (any turn with _PLAN_ALWAYS) with a
// `plan` item of that text; _REFUSE_COLLAB refuses a collaborationMode,
// _REFUSE_TURN_POLICY an approvalPolicy / sandboxPolicy, _REFUSE_SUMMARY a summary. Threads report
// PUPPETEER_FIXTURE_THREAD_EFFORT as their reasoningEffort.
// thread/backgroundTerminals/* (test-bg-terminals.mjs) are always recorded.
// PUPPETEER_FIXTURE_BG_TERMINALS: a JSON array of terminals that `list` answers
// as { data } and `terminate` removes by processId (PUPPETEER_FIXTURE_BG_LISTS_LEFT:
// the terminals end on their own after that many lists); `unknown` (no such
// methods) or `error` (both fail).
import { appendFileSync, readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { join } from 'node:path'

// A session reads codex's configured MCP servers first (mcp-guard.mjs): none.
if (process.argv[2] === 'mcp') {
  process.stdout.write('[]\n')
  process.exit(0)
}

const out = process.env.PUPPETEER_FRAMING_RPC_OUT
let buffer = ''
let refusedTurn = false
const send = (m) => process.stdout.write(JSON.stringify(m) + '\n')
const head = process.env.PUPPETEER_FIXTURE_CODEX === 'head'
const historyMode = process.env.PUPPETEER_FIXTURE_HISTORY_MODE || 'paginated'
const importMode = process.env.PUPPETEER_FIXTURE_IMPORT || 'ok'
const title = process.env.PUPPETEER_FIXTURE_THREAD_TITLE
const titleUpdate = process.env.PUPPETEER_FIXTURE_THREAD_TITLE_UPDATE
const threadName = title === undefined ? {} : { name: title }
const notifyTitle = (threadId, threadName) => send({
  jsonrpc: '2.0', method: 'thread/name/updated', params: { threadId, threadName },
})
const bgMode = process.env.PUPPETEER_FIXTURE_BG_TERMINALS || ''
let bgTerminals = bgMode.startsWith('[') ? JSON.parse(bgMode) : []
let bgListsLeft = Number(process.env.PUPPETEER_FIXTURE_BG_LISTS_LEFT) || Infinity
const known = (method) => !(bgMode === 'unknown' && method.startsWith('thread/backgroundTerminals/')) && (head ? method !== 'thread/rollback' : method !== 'thread/revert') &&
  !(importMode === 'unknown' && method === 'externalAgentConfig/import')

function recordImport(session) {
  const path = realpathSync(session.path)
  const record = {
    source_path: path,
    content_sha256: createHash('sha256').update(readFileSync(path)).digest('hex'),
    imported_thread_id: 'imported-thread',
    imported_at: importMode === 'stale' ? 1 : Math.floor(Date.now() / 1000),
  }
  writeFileSync(join(process.env.CODEX_HOME, 'external_agent_session_imports.json'), JSON.stringify({ records: [record] }))
}

process.stdin.on('data', (chunk) => {
  buffer += chunk.toString()
  let nl
  while ((nl = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, nl).trim()
    buffer = buffer.slice(nl + 1)
    if (!line) continue
    let m
    try { m = JSON.parse(line) } catch { continue }
    if (['thread/start', 'thread/resume', 'thread/fork', 'thread/rollback', 'thread/revert', 'externalAgentConfig/import', 'config/read', 'turn/start', 'turn/steer'].includes(m.method) ||
      m.method?.startsWith('thread/backgroundTerminals/')) {
      appendFileSync(out, JSON.stringify({ id: m.id, method: m.method, params: m.params }) + '\n')
    }
    if (m.id === undefined) continue
    if (!known(m.method)) {
      // How the app-server refuses a method it does not have.
      send({ jsonrpc: '2.0', id: m.id, error: { code: -32600, message: `Invalid request: unknown variant \`${m.method}\`, expected one of \`initialize\`` } })
    } else if (m.method?.startsWith('thread/backgroundTerminals/')) {
      if (bgMode === 'error') {
        send({ jsonrpc: '2.0', id: m.id, error: { code: -32000, message: 'boom' } })
        continue
      }
      if (m.method.endsWith('/terminate')) bgTerminals = bgTerminals.filter((t) => t.processId !== m.params.processId)
      if (m.method.endsWith('/list') && --bgListsLeft < 0) bgTerminals = []
      send({ jsonrpc: '2.0', id: m.id, result: m.method.endsWith('/list') ? { data: bgTerminals } : {} })
    } else if (m.method === 'thread/start') {
      if (titleUpdate) notifyTitle('fixture-thread', titleUpdate)
      send({ jsonrpc: '2.0', id: m.id, result: { thread: { id: 'fixture-thread', ...threadName, preview: 'Prompt preview' }, model: 'fixture', reasoningEffort: process.env.PUPPETEER_FIXTURE_THREAD_EFFORT || null } })
    } else if (m.method === 'config/read') {
      if (process.env.PUPPETEER_FIXTURE_CONFIG_SILENT) continue
      send(process.env.PUPPETEER_FIXTURE_CONFIG_FAIL
        ? { jsonrpc: '2.0', id: m.id, error: { code: -32603, message: 'config unreadable' } }
        : { jsonrpc: '2.0', id: m.id, result: { config: JSON.parse(process.env.PUPPETEER_FIXTURE_CONFIG || '{}') } })
    } else if (m.method === 'externalAgentConfig/import') {
      send({ jsonrpc: '2.0', id: m.id, result: {} })
      if (importMode === 'silent') continue
      setTimeout(() => {
        if (importMode !== 'none') recordImport(m.params.migrationItems[0].details.sessions[0])
        send({ jsonrpc: '2.0', method: 'externalAgentConfig/import/completed', params: {} })
      }, 50)
    } else if (m.method === 'thread/resume' || m.method === 'thread/fork') {
      // PUPPETEER_FIXTURE_REFUSE_POLICY: refuse a policy on resume/fork, like a
      // codex whose app-server does not know the fields.
      if (process.env.PUPPETEER_FIXTURE_REFUSE_POLICY && ('approvalPolicy' in m.params || 'sandbox' in m.params)) {
        send({ jsonrpc: '2.0', id: m.id, error: { code: -32600, message: 'Invalid request: unknown field `approvalPolicy`' } })
        continue
      }
      // PUPPETEER_FIXTURE_FORK_BUSY: refuse thread/fork like a codex whose source
      // thread is still running a turn (a side chat forked too early, TU-09).
      if (process.env.PUPPETEER_FIXTURE_FORK_BUSY && m.method === 'thread/fork') {
        send({ jsonrpc: '2.0', id: m.id, error: { code: -32600, message: 'thread has an active turn' } })
        continue
      }
      // PUPPETEER_FIXTURE_TURNS: how many turns the resumed (or copied) thread holds.
      const held = process.env.PUPPETEER_FIXTURE_TURNS
      const turns = held ? { turns: Array.from({ length: Number(held) }, (_, i) => ({ id: `t${i}` })) } : {}
      const mode = head && historyMode !== 'none' ? { historyMode } : {}
      // A fork is a new thread — unless PUPPETEER_FIXTURE_FORK_SAME_ID (a broken server).
      const id = m.method === 'thread/fork' && !process.env.PUPPETEER_FIXTURE_FORK_SAME_ID ? `fork-of-${m.params.threadId}` : m.params.threadId
      send({ jsonrpc: '2.0', id: m.id, result: { thread: { id, ...mode, ...turns, ...threadName }, model: 'fixture', reasoningEffort: process.env.PUPPETEER_FIXTURE_THREAD_EFFORT || null } })
    } else if (m.method === 'turn/start') {
      if (titleUpdate) {
        notifyTitle('other-thread', 'Other thread name')
        notifyTitle(undefined, 'Update with no thread id')
        notifyTitle(m.params.threadId, ' ')
        notifyTitle(m.params.threadId, titleUpdate)
      }
      // PUPPETEER_FIXTURE_FAIL_FIRST_TURN: refuse the first turn/start.
      if (process.env.PUPPETEER_FIXTURE_FAIL_FIRST_TURN && !refusedTurn) {
        refusedTurn = true
        send({ jsonrpc: '2.0', id: m.id, error: { code: -32600, message: 'bad input' } })
        continue
      }
      const refuse = (process.env.PUPPETEER_FIXTURE_REFUSE_COLLAB && 'collaborationMode' in m.params && 'collaborationMode') ||
        (process.env.PUPPETEER_FIXTURE_REFUSE_TURN_POLICY && ['approvalPolicy', 'sandboxPolicy'].find((k) => k in m.params)) ||
        (process.env.PUPPETEER_FIXTURE_REFUSE_SUMMARY && 'summary' in m.params && 'summary')
      if (refuse) {
        send({ jsonrpc: '2.0', id: m.id, error: { code: -32600, message: `Invalid request: unknown field \`${refuse}\`` } })
        continue
      }
      const turn = { id: `turn-${m.id}` }
      send({ jsonrpc: '2.0', id: m.id, result: { turn } })
      const completeMs = process.env.PUPPETEER_FIXTURE_COMPLETE_MS
      const planText = process.env.PUPPETEER_FIXTURE_PLAN_TEXT
      const planned = planText && (m.params.collaborationMode?.mode === 'plan' || process.env.PUPPETEER_FIXTURE_PLAN_ALWAYS)
      if (completeMs) {
        setTimeout(() => {
          if (planned) send({ jsonrpc: '2.0', method: 'item/completed', params: { threadId: m.params.threadId, turnId: turn.id, item: { id: `plan-${m.id}`, type: 'plan', text: planText } } })
          appendFileSync(out, JSON.stringify({ method: 'turn/completed', params: { turnId: turn.id } }) + '\n')
          send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: m.params.threadId, turn } })
        }, Number(completeMs))
      }
    } else if (m.method === 'turn/steer') {
      // PUPPETEER_FIXTURE_STEER_ERROR: refuse it like a turn that just ended.
      const refuse = process.env.PUPPETEER_FIXTURE_STEER_ERROR
      send(refuse
        ? { jsonrpc: '2.0', id: m.id, error: { code: -32600, message: refuse } }
        : { jsonrpc: '2.0', id: m.id, result: { turnId: m.params.expectedTurnId } })
    } else {
      send({ jsonrpc: '2.0', id: m.id, result: {} })
    }
  }
})
