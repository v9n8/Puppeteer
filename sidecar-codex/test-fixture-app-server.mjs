#!/usr/bin/env node
// Deterministic JSON-RPC fixture for test-deny.mjs (and the other approval
// tests), with PUPPETEER_FIXTURE_USAGE for test-usage.mjs,
// test-turn-outcome.mjs, test-max-turns.mjs, test-verify-on-stop.mjs,
// test-compact-limit.mjs and test-extra-roots.mjs, with PUPPETEER_FIXTURE_RPC for
// test-rpc-timeout.mjs and test-late-turn-start.mjs, with PUPPETEER_FIXTURE_ITEMS
// (or _ITEMS_FILE) for test-items.mjs (plus
// PUPPETEER_FIXTURE_SLASH, _UNKNOWN and _REFUSE for test-slash.mjs, _LISTS for
// test-slash-catalog.mjs), with PUPPETEER_FIXTURE_DECLINE_NO_ITEM for
// test-deny-then-allow.mjs, and
// with PUPPETEER_FIXTURE_USER_INPUT for test-user-input.mjs. With no mode,
// skills/list and plugin/list get empty lists at once.
import { writeFileSync, appendFileSync, readFileSync } from 'node:fs'

// `codex mcp list --json` (asked by every sidecar, mcp-guard.mjs): one configured server,
// or — PUPPETEER_FIXTURE_MCP_LIST=fail|garbage|object — a failing / unparsable answer,
// or (`quoted`) a server whose name only a quoted TOML key can hold, or
// (`typed`) one server of each transport kind, an unknown one and one without.
if (process.argv.includes('mcp')) {
  const mode = process.env.PUPPETEER_FIXTURE_MCP_LIST
  if (mode === 'fail') {
    process.stderr.write('boom')
    process.exit(2)
  }
  if (mode === 'garbage') process.stdout.write('not json')
  else if (mode === 'object') process.stdout.write('{"servers":[]}')
  else if (mode === 'quoted') process.stdout.write(JSON.stringify([{ name: 'user_server', enabled: true }, { name: 'my.srv', enabled: true }]))
  else if (mode === 'typed') {
    process.stdout.write(JSON.stringify([
      { name: 'user_server', enabled: true, transport: { type: 'stdio', command: 'u' } },
      { name: 'web_srv', enabled: true, transport: { type: 'streamable_http', url: 'https://w' } },
      { name: 'odd_srv', enabled: true, transport: { type: 'something_new' } },
      { name: 'bare_srv', enabled: true },
    ]))
  } else process.stdout.write(JSON.stringify([{ name: 'user_server', enabled: true, transport: { type: 'stdio', command: 'u' } }]))
  process.exit(0)
}
// When set, record argv and every client request as JSON lines.
const fixtureLog = process.env.PUPPETEER_FIXTURE_LOG
if (fixtureLog) {
  // Which MCP header env vars codex got (names only), and whether it has the
  // run's proxy credential to resolve an `env_http_headers` ref.
  const mcpEnv = Object.keys(process.env).filter((k) => k.startsWith('PUPPETEER_MCP_HTTP_'))
  appendFileSync(fixtureLog, JSON.stringify({ argv: process.argv.slice(2), mcpEnv, proxyToken: 'PUPPETEER_PROXY_TOKEN' in process.env }) + '\n')
}

const marker = process.env.PUPPETEER_DENY_TEST_MARKER
const mcpMode = process.env.PUPPETEER_MCP_PERMISSION_KEY_TEST === '1'
// Codex's real app-server v2 elicitation has no `toolName` field; this mode
// reproduces that so the per-server permission key stays covered.
const mcpOmitToolName = process.env.PUPPETEER_MCP_OMIT_TOOLNAME === '1'
// When set, record the approval decision the sidecar sent so a test can assert
// it (e.g. `acceptForSession` for an "always" allow). In user-input mode, the
// whole reply as JSON.
const decisionOut = process.env.PUPPETEER_DECISION_OUT
// A declined command gets no item at all (codex skipped it): only `turn/completed`.
const declineNoItem = process.env.PUPPETEER_FIXTURE_DECLINE_NO_ITEM === '1'
// User-input mode: the turn asks the user two questions (request_user_input),
// one of them an MCP tool approval as codex words it.
const userInputMode = process.env.PUPPETEER_FIXTURE_USER_INPUT === '1'
// With it, the turn asks only the MCP tool approval question.
const approvalOnly = process.env.PUPPETEER_FIXTURE_APPROVAL_ONLY === '1'
let buffer = ''

function send(message) {
  process.stdout.write(JSON.stringify(message) + '\n')
}

// account/read, asked first by every session (account-check.mjs).
// PUPPETEER_FIXTURE_ACCOUNT: unset = signed in; `signed-out` = no login on an
// account that needs one; `none` = no auth needed ({}); `unknown` = an older
// codex without the method (-32601); `invalid` = one that refuses it (-32600);
// `silent` = never answered (test-not-logged-in.mjs).
function answerAccount(message) {
  const mode = process.env.PUPPETEER_FIXTURE_ACCOUNT
  const reply = (body) => send({ jsonrpc: '2.0', id: message.id, ...body })
  if (mode === 'silent') return
  if (mode === 'unknown') return reply({ error: { code: -32601, message: 'method not found' } })
  if (mode === 'invalid') return reply({ error: { code: -32600, message: 'Invalid request: unknown variant `account/read`' } })
  if (mode === 'none') return reply({ result: {} })
  const account = mode === 'signed-out' ? null : { type: 'chatgpt', email: 'fixture@example.com' }
  reply({ result: { account, requiresOpenaiAuth: true } })
}

// Usage mode: PUPPETEER_FIXTURE_USAGE is a JSON script
//   { replay?: TokenUsageBreakdown, replayLate?: bool, turns: [{ fail?: bool, updates?: [ThreadTokenUsage], noTurnId?: bool,
//     errors?: [{ error: TurnError, willRetry: bool }], status?: TurnStatus, error?: TurnError, items?: [ThreadItem] }] }
// `replay` is the stored total codex sends on thread/resume (right after its
// reply, or with `replayLate` after the first turn/start reply); turn N plays
// turns[N]: refused, or turn/started + its `items` (item/completed each) + its
// usage updates + its `error` notifications + turn/completed (with `status`,
// default completed, and `error`) (test-verify-on-stop.mjs).
// A turn with `everyMs` sends its updates that far apart instead, round and
// round up to `maxUpdates` (default 40), and a turn/interrupt ends it
// `interrupted` (test-max-turns.mjs). PUPPETEER_FIXTURE_LIST_MS delays the
// background-terminal list reply (test-verify-on-stop.mjs).
// `revertError` answers every thread/revert with that error (test-overload-retry.mjs).
const usageScript = process.env.PUPPETEER_FIXTURE_USAGE ? JSON.parse(process.env.PUPPETEER_FIXTURE_USAGE) : null
let usageTurn = 0
// The paced turn in flight: its id and timer.
let pacedTurn = null
const replayUsage = () => send({
  jsonrpc: '2.0',
  method: 'thread/tokenUsage/updated',
  params: { threadId: 'fixture-thread', turnId: 'old-turn', tokenUsage: { total: usageScript.replay, last: usageScript.replay, modelContextWindow: usageScript.replayWindow ?? null } },
})

const sendItems = (script, turn) => {
  for (const item of script.items || []) send({ jsonrpc: '2.0', method: 'item/completed', params: { threadId: 'fixture-thread', turnId: turn.id, item } })
}

function handleUsage(message) {
  if (message.id === undefined) return
  if (message.method === 'thread/start' || message.method === 'thread/resume' || message.method === 'thread/fork') {
    send({ jsonrpc: '2.0', id: message.id, result: { thread: { id: 'fixture-thread' }, model: usageScript.model === null ? undefined : usageScript.model || 'fixture' } })
    if (message.method === 'thread/resume' && usageScript.replay && !usageScript.replayLate) replayUsage()
  } else if (message.method === 'turn/start') {
    const n = usageTurn++
    const script = usageScript.turns[n] || {}
    for (const msg of script.before || []) send({ jsonrpc: '2.0', ...msg })
    if (script.fail) {
      send({ jsonrpc: '2.0', id: message.id, error: { code: -32600, message: 'bad input' } })
      return
    }
    const turn = script.idless ? {} : { id: `turn-${n}` }
    send({ jsonrpc: '2.0', id: message.id, result: { turn } })
    if (n === 0 && usageScript.replay && usageScript.replayLate) replayUsage()
    if (script.everyMs) {
      send({ jsonrpc: '2.0', method: 'turn/started', params: { threadId: 'fixture-thread', turn } })
      sendItems(script, turn)
      const updates = script.updates || []
      let sent = 0
      const finish = (status) => {
        clearInterval(pacedTurn.timer)
        pacedTurn = null
        send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: 'fixture-thread', turn: { ...turn, status } } })
      }
      pacedTurn = {
        id: turn.id,
        finish,
        timer: setInterval(() => {
          if (sent >= (script.maxUpdates ?? 40)) return finish('completed')
          const tokenUsage = updates[sent++ % updates.length]
          send({ jsonrpc: '2.0', method: 'thread/tokenUsage/updated', params: { threadId: 'fixture-thread', turnId: turn.id, tokenUsage } })
        }, script.everyMs),
      }
      return
    }
    const play = () => {
      if (!script.skipStarted) send({ jsonrpc: '2.0', method: 'turn/started', params: { threadId: 'fixture-thread', turn } })
      sendItems(script, turn)
      for (const msg of script.events || []) send({ jsonrpc: '2.0', ...msg })
      for (const tokenUsage of script.updates || []) {
        const params = { threadId: 'fixture-thread', tokenUsage }
        if (!script.noTurnId) params.turnId = turn.id
        send({ jsonrpc: '2.0', method: 'thread/tokenUsage/updated', params })
      }
      for (const e of script.errors || []) {
        send({ jsonrpc: '2.0', method: 'error', params: { ...e, threadId: 'fixture-thread', turnId: turn.id } })
      }
      const done = { ...turn, status: script.status || 'completed', error: script.error ?? null }
      if (!script.skipCompleted) send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: 'fixture-thread', turn: done } })
    }
    if (script.immediate) play()
    // Later, like a real model request: never in the same read as the reply.
    else setTimeout(play, 30)
  } else if (message.method === 'thread/backgroundTerminals/list' && process.env.PUPPETEER_FIXTURE_LIST_MS) {
    setTimeout(() => send({ jsonrpc: '2.0', id: message.id, result: {} }), Number(process.env.PUPPETEER_FIXTURE_LIST_MS))
  } else if (message.method === 'turn/interrupt' && pacedTurn?.id === message.params?.turnId) {
    send({ jsonrpc: '2.0', id: message.id, result: {} })
    pacedTurn.finish('interrupted')
  } else if (message.method === 'thread/revert' && usageScript.revertError) {
    send({ jsonrpc: '2.0', id: message.id, error: usageScript.revertError })
  } else {
    send({ jsonrpc: '2.0', id: message.id, result: {} })
  }
}

// RPC mode: PUPPETEER_FIXTURE_RPC is
//   silent-initialize      never answers initialize;
//   exit-on-thread-start   exits (code 3) on thread/start, without answering;
//   silent-turn-start      never answers turn/start;
//   long-turn              a turn runs until a turn/interrupt request ends it;
//   late-turn-start        the first turn/start is answered only when the second
//                          one comes, followed at once by that first (ghost)
//                          turn's items and turn/completed; the second turn's
//                          reply comes 100 ms later, then its turn;
//   late-turn-started      the first turn/start's turn/started and a delta come
//                          after 1 s, its reply after 1.3 s;
//   flood-turn             the turn streams 400 deltas of 2 KB, then runs until a
//                          turn/interrupt request ends it.
// Writes one stderr line at start, for the sidecar's error tail.
const rpcMode = process.env.PUPPETEER_FIXTURE_RPC || null
if (rpcMode) process.stderr.write(`fixture: mode ${rpcMode}\n`)

function handleRpc(message) {
  if (message.id === undefined) return
  const reply = (result) => send({ jsonrpc: '2.0', id: message.id, result })
  if (message.method === 'initialize') {
    if (rpcMode !== 'silent-initialize') reply({})
  } else if (message.method === 'thread/start') {
    if (rpcMode === 'exit-on-thread-start') process.exit(3)
    reply({ thread: { id: 'fixture-thread' }, model: 'fixture' })
  } else if (message.method === 'turn/start') {
    turnStarts++
    if (rpcMode === 'late-turn-start') lateTurnStart(message, reply)
    else if (rpcMode === 'late-turn-started') lateTurnStarted(message)
    else if (rpcMode !== 'silent-turn-start') reply({ turn: { id: 'fixture-turn' } })
    if (rpcMode === 'flood-turn') setTimeout(flood, 30)
  } else if (message.method === 'turn/interrupt') {
    reply({})
    // The ghost of late-turn-start already completed on its own.
    if (rpcMode !== 'late-turn-start') send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: 'fixture-thread', turn: { id: message.params.turnId, status: 'interrupted' } } })
  } else {
    reply({})
  }
}

let turnStarts = 0
let lateStartId = null
const notify = (method, params) => send({ jsonrpc: '2.0', method, params: { threadId: 'fixture-thread', ...params } })
const agentText = (turnId, id, text) => notify('item/completed', { turnId, item: { id, type: 'agentMessage', text } })

function lateTurnStart(message, reply) {
  if (turnStarts === 1) { lateStartId = message.id; return }
  send({ jsonrpc: '2.0', id: lateStartId, result: { turn: { id: 'ghost-turn' } } })
  notify('item/started', { turnId: 'ghost-turn', item: { id: 'ghost-item', type: 'agentMessage', text: '' } })
  notify('item/agentMessage/delta', { turnId: 'ghost-turn', itemId: 'ghost-item', delta: 'ghost text' })
  agentText('ghost-turn', 'ghost-item', 'ghost text')
  notify('turn/completed', { turn: { id: 'ghost-turn', status: 'completed' } })
  setTimeout(() => {
    reply({ turn: { id: 'turn-2' } })
    setTimeout(() => {
      notify('turn/started', { turn: { id: 'turn-2' } })
      agentText('turn-2', 'second-item', 'second text')
      notify('turn/completed', { turn: { id: 'turn-2', status: 'completed' } })
    }, 30)
  }, 100)
}

function lateTurnStarted(message) {
  setTimeout(() => {
    notify('turn/started', { turn: { id: 'ghost-turn' } })
    notify('item/agentMessage/delta', { turnId: 'ghost-turn', itemId: 'ghost-item', delta: 'ghost text' })
  }, 1000)
  setTimeout(() => send({ jsonrpc: '2.0', id: message.id, result: { turn: { id: 'ghost-turn' } } }), 1300)
}

function flood() {
  const delta = 'f'.repeat(2048)
  for (let i = 0; i < 400; i++) notify('item/agentMessage/delta', { turnId: 'fixture-turn', itemId: 'flood', delta })
}

// Items mode: PUPPETEER_FIXTURE_ITEMS is a JSON array of messages (notifications
// or server requests) sent as they are after the turn/start reply, then
// turn/completed — or, when an entry is `{ "hold": true }`, only once a
// turn/interrupt ends the turn. Every client message, replies included, goes to the log.
// PUPPETEER_FIXTURE_SLASH is a JSON object { "<method>": [messages] } for the
// calls that start a turn without turn/start (thread/compact/start, review/start):
// each gets its 0.154 reply, then its messages the same way.
// PUPPETEER_FIXTURE_UNKNOWN is a comma list of methods refused as unknown (-32601),
// PUPPETEER_FIXTURE_REFUSE one of methods refused for their params (-32600).
// PUPPETEER_FIXTURE_ITEMS_FILE names a file holding the same JSON, for a script
// too big for the environment (Windows caps it at 32 767 chars; test-exit-drain.mjs).
const itemsJson = process.env.PUPPETEER_FIXTURE_ITEMS_FILE ? readFileSync(process.env.PUPPETEER_FIXTURE_ITEMS_FILE, 'utf8') : process.env.PUPPETEER_FIXTURE_ITEMS
const itemsScript = itemsJson ? JSON.parse(itemsJson) : null
const slashScript = process.env.PUPPETEER_FIXTURE_SLASH ? JSON.parse(process.env.PUPPETEER_FIXTURE_SLASH) : {}
const unknownMethods = (process.env.PUPPETEER_FIXTURE_UNKNOWN || '').split(',').filter(Boolean)
const refusedMethods = (process.env.PUPPETEER_FIXTURE_REFUSE || '').split(',').filter(Boolean)
const slashReplies = {
  'thread/compact/start': {},
  'review/start': { reviewThreadId: 'fixture-thread', turn: { id: 'fixture-turn' } },
}
// test-slash-catalog.mjs: PUPPETEER_FIXTURE_LISTS (JSON), or the file named by
// PUPPETEER_FIXTURE_LISTS_FILE read on each call, maps a list method to its
// answer: a result, { error }, { delay, reply } or "hang" (never answered).
function listReplies() {
  const file = process.env.PUPPETEER_FIXTURE_LISTS_FILE
  return JSON.parse(file ? readFileSync(file, 'utf8') : process.env.PUPPETEER_FIXTURE_LISTS || '{}')
}
function answerList(message, reply) {
  if (reply === 'hang') return
  if (reply?.delay) { setTimeout(() => answerList(message, reply.reply), reply.delay); return }
  if (reply?.error) send({ jsonrpc: '2.0', id: message.id, error: reply.error })
  else send({ jsonrpc: '2.0', id: message.id, result: reply })
}
// The turn played last waits for a turn/interrupt.
let held = false

// An entry { wait: <ms> } pauses the script that long before the next entry.
function playTurn(messages) {
  held = messages.some((m) => m.hold)
  const rest = messages.filter((m) => !m.hold)
  const step = (i) => {
    for (; i < rest.length; i++) {
      if (rest[i].wait) { setTimeout(() => step(i + 1), rest[i].wait); return }
      send({ jsonrpc: '2.0', ...rest[i] })
    }
    if (!held) send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: 'fixture-thread', turn: { id: 'fixture-turn', status: 'completed' } } })
  }
  setTimeout(() => step(0), 30)
}

function handleItems(message) {
  if (fixtureLog && !message.method) appendFileSync(fixtureLog, JSON.stringify({ id: message.id, result: message.result }) + '\n')
  if (message.id === undefined || !message.method) return
  if (unknownMethods.includes(message.method)) {
    send({ jsonrpc: '2.0', id: message.id, error: { code: -32601, message: 'method not found' } })
  } else if (refusedMethods.includes(message.method)) {
    send({ jsonrpc: '2.0', id: message.id, error: { code: -32600, message: 'Invalid request: missing field `threadId`' } })
  } else if (message.method === 'thread/start') {
    send({ jsonrpc: '2.0', id: message.id, result: { thread: { id: 'fixture-thread' }, model: 'fixture' } })
  } else if (message.method === 'turn/start') {
    send({ jsonrpc: '2.0', id: message.id, result: { turn: { id: 'fixture-turn' } } })
    playTurn(itemsScript)
  } else if (message.method in slashReplies) {
    send({ jsonrpc: '2.0', id: message.id, result: slashReplies[message.method] })
    playTurn(slashScript[message.method] || [])
  } else if (message.method in listReplies()) {
    answerList(message, listReplies()[message.method])
  } else if (message.method === 'turn/interrupt' && held) {
    send({ jsonrpc: '2.0', id: message.id, result: {} })
    send({ jsonrpc: '2.0', method: 'turn/completed', params: { threadId: 'fixture-thread', turn: { id: 'fixture-turn', status: 'interrupted' } } })
  } else {
    send({ jsonrpc: '2.0', id: message.id, result: {} })
  }
}

process.stdin.on('data', (chunk) => {
  buffer += chunk.toString()
  let newline
  while ((newline = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, newline).trim()
    buffer = buffer.slice(newline + 1)
    if (!line) continue
    let message
    try { message = JSON.parse(line) } catch { continue }
    if (fixtureLog && message.method) appendFileSync(fixtureLog, JSON.stringify({ id: message.id, method: message.method, params: message.params }) + '\n')
    // The turn-summary lookup (turn-summary.mjs) reads the config before a turn in every mode.
    if (message.method === 'config/read') { send({ jsonrpc: '2.0', id: message.id, result: { config: {} } }); continue }
    if (message.method === 'account/read') { answerAccount(message); continue }
    if (usageScript) { handleUsage(message); continue }
    if (rpcMode) { handleRpc(message); continue }
    if (itemsScript) { handleItems(message); continue }

    if (message.method === 'initialize') {
      send({ jsonrpc: '2.0', id: message.id, result: {} })
    } else if (message.method === 'thread/start') {
      send({
        jsonrpc: '2.0',
        id: message.id,
        result: { thread: { id: 'fixture-thread' }, model: 'fixture' },
      })
    } else if (message.method === 'account/rateLimits/read' || message.method === 'skills/list' || message.method === 'plugin/list') {
      send({ jsonrpc: '2.0', id: message.id, result: {} })
    } else if (message.method === 'turn/start') {
      send({ jsonrpc: '2.0', id: message.id, result: { turn: { id: 'fixture-turn' } } })
      if (userInputMode) {
        send({
          jsonrpc: '2.0',
          id: 93,
          method: 'item/tool/requestUserInput',
          params: {
            threadId: 'fixture-thread',
            turnId: 'fixture-turn',
            itemId: 'fixture-call',
            questions: [
              ...(approvalOnly ? [] : [{
                id: 'color',
                header: 'Theme',
                question: 'Which color?',
                isOther: true,
                isSecret: false,
                options: [{ label: 'Red', description: 'Warm' }, { label: 'Blue', description: 'Cool' }],
              }]),
              {
                id: 'mcp_tool_call_approval_call-1',
                header: 'Approve app tool call?',
                question: 'Allow Drive to run tool "list_files"?',
                isOther: false,
                isSecret: false,
                options: [
                  { label: 'Allow', description: 'Run the tool and continue.' },
                  { label: 'Allow for this session', description: 'Run the tool and remember this choice for this session.' },
                  { label: 'Cancel', description: 'Cancel this tool call' },
                ],
              },
            ],
          },
        })
        continue
      }
      if (mcpMode) {
        send({
          jsonrpc: '2.0',
          id: 92,
          method: 'mcpServer/elicitation/request',
          params: {
            serverName: 'Google Drive',
            ...(mcpOmitToolName ? {} : { toolName: 'list_files' }),
            mode: process.env.PUPPETEER_MCP_ELICITATION_MODE || 'permission',
            // A form's fields (test-mcp-approval-mode.mjs), as JSON.
            ...(process.env.PUPPETEER_MCP_ELICITATION_SCHEMA ? { requestedSchema: JSON.parse(process.env.PUPPETEER_MCP_ELICITATION_SCHEMA) } : {}),
            message: 'Allow listing Drive files?',
          },
        })
        continue
      }
      send({
        jsonrpc: '2.0',
        id: 91,
        method: 'item/commandExecution/requestApproval',
        params: { command: `touch ${marker}`, reason: 'fixture approval' },
      })
    } else if (message.id === 91 && message.result) {
      const decision = message.result.decision
      if (decisionOut) writeFileSync(decisionOut, String(decision))
      const denied = decision === 'cancel' || decision === 'decline'
      if (!denied && marker) writeFileSync(marker, 'executed')
      if (!(denied && declineNoItem)) send({
        jsonrpc: '2.0',
        method: 'item/completed',
        params: {
          item: {
            id: 'fixture-command',
            type: 'commandExecution',
            command: `touch ${marker}`,
            status: denied ? 'declined' : 'completed',
            exitCode: denied ? null : 0,
            aggregatedOutput: '',
          },
        },
      })
      send({
        jsonrpc: '2.0',
        method: 'turn/completed',
        params: { turn: { id: 'fixture-turn', status: 'completed' } },
      })
    } else if (message.id === 93 && message.result) {
      if (decisionOut) writeFileSync(decisionOut, JSON.stringify(message.result))
      send({
        jsonrpc: '2.0',
        method: 'turn/completed',
        params: { turn: { id: 'fixture-turn', status: 'completed' } },
      })
    } else if (message.id === 92 && message.result) {
      if (decisionOut) writeFileSync(decisionOut, JSON.stringify(message.result))
      send({
        jsonrpc: '2.0',
        method: 'turn/completed',
        params: { turn: { id: 'fixture-turn', status: 'completed' } },
      })
    }
  }
})
