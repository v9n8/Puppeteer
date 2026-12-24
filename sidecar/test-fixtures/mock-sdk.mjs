// Minimal stand-in for `query()` of @anthropic-ai/claude-agent-sdk, driven by
// MOCK_SCENARIO. Like the real SDK, it keeps the turn running after the input
// stream ends, so a tool can still ask for permission once stdin is closed.
//
//   permission  — one turn whose tool (MOCK_ASK_TOOL, default Write) asks
//                 permission; reports the decision.
//   abort       — the CLI withdraws the request (signal aborts) after 200ms.
//   after-close — waits for the input to end, THEN a tool asks permission.
//   throw       — the session loop fails (like a CLI crash).
//   echo        — after init, echoes every later input message (`mock_input`).
//   context     — a turn per input; getContextUsage() answers like the real
//                 control channel, on the message stream: only once the
//                 consumer pulls the next message.
//   capture-hold — a turn per input; every usage and getContextUsage() request
//                 waits until an input says `resolve` or `reject`; held ones
//                 reject when the input ends (as the SDK does on close). Each
//                 result, and a last `mock_calls` line, list the requests so far
//                 (`mock_calls`: { method, options }).
//   max-turns   — the turn ends on `options.maxTurns` (`error_max_turns`), or
//                 succeeds when there is none.
//   interrupt   — the turn runs until `interrupt()` is called, then ends the
//                 way an interrupted turn does.
//   bg-task     — the turn ends with a background task alive (`bash-1`);
//                 `stopTask('bash-1')` empties the live set, another id rejects.
//   task-output — a foreground Bash task (`bmock1`, tool use `toolu_tail`) runs
//                 for MOCK_TAIL_MS (default 1500), then its tool result, then the
//                 turn's result.
//   verify-stop — a turn per input, scripted by MOCK_TURNS (JSON, one entry per
//                 turn): `tools` [{ tool, command?, failed? }] go through the
//                 tool hooks, then the Stop hook runs like the CLI's loop (after a
//                 block: `afterBlock` tools, then Stop again with
//                 `stop_hook_active` set, unless the turn says `activeFlag: false`).
//                 The result lists every Stop hook output (`mock_stops`).
//   agent-calls — one turn: every `Agent` input in MOCK_AGENT_CALLS (JSON list)
//                 goes through the PreToolUse hooks (tool_use_id `toolu_<i>`); the
//                 result lists each hook output (`mock_pre`).
//   mcp-calls   — one turn: every { tool, server } in MOCK_MCP_CALLS (JSON list)
//                 goes through the PreToolUse hooks with `mcp_server` = server, then,
//                 unless a hook denied it, through canUseTool with `mcpServer`; the
//                 result lists each outcome (`mock_calls`). MOCK_MCP_INIT (JSON
//                 list) is the init message's `mcp_servers`, in any scenario.
//   MOCK_MCP_STATUS (JSON list, any scenario): what `mcpServerStatus()` answers
//                 (the MCP probe); `"fail"` makes it reject. With MOCK_OPTIONS_FILE the
//                 options are written there when it is called.
//   MOCK_SUPPORTED_MODELS (JSON list, any scenario): what `supportedModels()` answers
//                 (the model list); `"fail"` makes it reject, `"hang"` never answer.
//                 MOCK_OPTIONS_FILE as above.
//   MOCK_CONTEXT_PROBE (JSON, model → answer; any scenario): what `getContextUsage()`
//                 answers for the query of that model (the context probe): a number is
//                 the `maxTokens` (`model` = the model), an object the whole answer,
//                 `"throw"` rejects, `"hang"` never answers. With MOCK_CALLS_FILE every
//                 query (its options, functions as `"function"`), getContextUsage, close
//                 and the end of the prompt stream (`prompt`, `done`) append a line
//                 there. MOCK_CLOSE_HANG=1: `close()` keeps the process alive.
//   suggestion  — one turn; once the input ends, a `prompt_suggestion` follows its
//                 result when `options.promptSuggestions` is on (like the CLI).
//   elicitation — one turn: every ElicitationRequest in MOCK_ELICITATIONS (JSON
//                 list) goes, one after another, to `options.onElicitation` with
//                 `{ signal, requestId: 'req_<i>' }`. Per entry: `abortMs` aborts the
//                 signal after that long (the CLI withdraws it); `afterClose` waits
//                 for the input to end first. The result lists each answer, `'none'`
//                 when the callback is not set (`mock_elicitations`).
//   validate    — a model check (`validate_model`): writes the options to
//                 MOCK_OPTIONS_FILE (the check sends no init message to echo them
//                 in), passes MOCK_STDERR to `options.stderr`, then succeeds.
//   Any scenario: `setModel`, `applyFlagSettings` and `setPermissionMode` (the
//                 live reconfigure) each write `{ "mock_call": name, "args": [...] }`
//                 to stderr; MOCK_RECONFIGURE_FAIL=<name> makes that one reject.
//                 MOCK_SETTER_LINES (JSON, setter name → messages; scenario `echo`):
//                 what the CLI emits on its own once that setter resolved.

import { appendFileSync, writeFileSync } from 'node:fs'

export function query({ prompt, options }) {
  const scenario = process.env.MOCK_SCENARIO || 'permission'
  const input = prompt[Symbol.asyncIterator]()

  async function ask(toolName) {
    const ac = new AbortController()
    if (scenario === 'abort') setTimeout(() => ac.abort(), 200)
    // MOCK_ASK_RULE: the ask comes from a user's permissions.ask rule.
    const askRule = process.env.MOCK_ASK_RULE ? { matchedAskRule: { source: 'userSettings', toolName } } : {}
    // MOCK_AGENT_ID: the ask comes from inside a sub-agent.
    const agent = process.env.MOCK_AGENT_ID ? { agentID: process.env.MOCK_AGENT_ID } : {}
    const res = await options.canUseTool(toolName, { file_path: 'out.txt' }, { signal: ac.signal, toolUseID: 'toolu_mock', ...askRule, ...agent })
    return { type: 'result', subtype: 'success', mock_tool: toolName, mock_behavior: res.behavior, mock_message: res.message ?? null }
  }

  // The hooks the CLI would call, matched like its tool matchers (`A|B`).
  const hooksFor = (event, toolName) => (options.hooks?.[event] || [])
    .filter((m) => !m.matcher || toolName === undefined || new RegExp(`^(${m.matcher})$`).test(toolName))
    .flatMap((m) => m.hooks)
  async function toolHooks({ tool, command, failed }) {
    const event = failed ? 'PostToolUseFailure' : 'PostToolUse'
    const tool_input = tool === 'Bash' ? { command } : { file_path: 'a.txt' }
    for (const hook of hooksFor(event, tool)) {
      await hook({ hook_event_name: event, tool_name: tool, tool_input }, 'toolu_mock', { signal: new AbortController().signal })
    }
  }
  async function stopHooks(active) {
    let out = {}
    for (const hook of hooksFor('Stop')) {
      out = await hook({ hook_event_name: 'Stop', stop_hook_active: active, last_assistant_message: 'Done.' }, undefined, { signal: new AbortController().signal })
    }
    return out
  }

  const contextAnswers = []
  // `capture-hold`: every request so far, and how to settle the held ones.
  const captureCalls = []
  const heldCaptures = []
  const holdCapture = (method, opts, answer) => {
    captureCalls.push({ method, options: opts ?? null })
    return new Promise((resolve, reject) => heldCaptures.push((how) => (how === 'resolve' ? resolve(answer) : reject(new Error('mock query closed')))))
  }
  // MOCK_SETTER_LINES waiting to be yielded, and the `echo` loop's wake-up.
  const setterLines = []
  let emitted = () => {}
  let interrupt
  const interrupted = new Promise((resolve) => { interrupt = resolve })
  let stopBash
  const bashStopped = new Promise((resolve) => { stopBash = resolve })

  async function* run() {
    const first = await input.next() // the first user prompt
    if (scenario === 'throw') throw new Error('mock CLI crashed')
    if (scenario === 'validate') {
      if (process.env.MOCK_OPTIONS_FILE) writeFileSync(process.env.MOCK_OPTIONS_FILE, JSON.stringify(options))
      if (process.env.MOCK_STDERR) options.stderr?.(process.env.MOCK_STDERR)
      yield { type: 'result', subtype: 'success', num_turns: 1 }
      return
    }
    // Echo the (JSON-safe) options and the first prompt so tests can assert what reached the SDK.
    yield { type: 'system', subtype: 'init', session_id: 'mock-session', model: 'mock', mock_options: JSON.parse(JSON.stringify(options)), mock_has_can_use_tool: typeof options.canUseTool === 'function', mock_first_input: first.value, ...(process.env.MOCK_MCP_INIT ? { mcp_servers: JSON.parse(process.env.MOCK_MCP_INIT) } : {}) }
    if (scenario === 'max-turns') {
      yield options.maxTurns
        ? { type: 'result', subtype: 'error_max_turns', is_error: true, num_turns: options.maxTurns + 1 }
        : { type: 'result', subtype: 'success', num_turns: 1 }
      while (!(await input.next()).done) { /* until stdin closes */ }
      return
    }
    if (scenario === 'suggestion') {
      yield { type: 'result', subtype: 'success', num_turns: 1 }
      while (!(await input.next()).done) { /* until stdin closes */ }
      if (options.promptSuggestions) yield { type: 'prompt_suggestion', suggestion: 'And the next step?', uuid: 'u1', session_id: 'mock-session' }
      return
    }
    if (scenario === 'interrupt') {
      await interrupted
      yield { type: 'result', subtype: 'error_during_execution', is_error: true, mock_interrupted: true }
      while (!(await input.next()).done) { /* until stdin closes */ }
      return
    }
    if (scenario === 'bg-task') {
      yield { type: 'system', subtype: 'background_tasks_changed', tasks: [{ task_id: 'bash-1', task_type: 'local_bash', description: 'grep -n foo' }] }
      yield { type: 'result', subtype: 'success' }
      await bashStopped
      yield { type: 'system', subtype: 'background_tasks_changed', tasks: [] }
      while (!(await input.next()).done) { /* until stdin closes */ }
      return
    }
    if (scenario === 'task-output') {
      const tail = Number(process.env.MOCK_TAIL_MS || 1500)
      yield { type: 'system', subtype: 'task_started', task_id: 'bmock1', tool_use_id: 'toolu_tail', description: 'echo', task_type: 'local_bash', is_backgrounded: false, session_id: 'mock-session' }
      await new Promise((resolve) => setTimeout(resolve, tail))
      yield { type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'toolu_tail', content: 'done' }] } }
      await new Promise((resolve) => setTimeout(resolve, tail / 2))
      yield { type: 'result', subtype: 'success' }
      while (!(await input.next()).done) { /* until stdin closes */ }
      return
    }
    if (scenario === 'verify-stop') {
      const turns = JSON.parse(process.env.MOCK_TURNS || '[]')
      for (let i = 0; ; i++) {
        const turn = turns[i] || {}
        for (const t of turn.tools || []) await toolHooks(t)
        const stops = []
        for (let active = false; stops.length < 5; active = turn.activeFlag !== false) {
          const out = await stopHooks(active)
          stops.push(out)
          if (out.decision !== 'block') break
          for (const t of turn.afterBlock || []) await toolHooks(t)
        }
        yield { type: 'result', subtype: 'success', mock_turn: i, mock_stops: stops }
        if ((await input.next()).done) return
      }
    }
    if (scenario === 'agent-calls') {
      const pre = []
      for (const [i, tool_input] of JSON.parse(process.env.MOCK_AGENT_CALLS || '[]').entries()) {
        for (const hook of hooksFor('PreToolUse', 'Agent')) {
          pre.push(await hook({ hook_event_name: 'PreToolUse', tool_name: 'Agent', tool_input, tool_use_id: `toolu_${i}` }, `toolu_${i}`, { signal: new AbortController().signal }))
        }
      }
      yield { type: 'result', subtype: 'success', mock_pre: pre }
      while (!(await input.next()).done) { /* until stdin closes */ }
      return
    }
    if (scenario === 'mcp-calls') {
      const calls = []
      for (const [i, { tool, server, input = {} }] of JSON.parse(process.env.MOCK_MCP_CALLS || '[]').entries()) {
        const signal = new AbortController().signal
        const provenance = server ? { mcp_server: server } : {}
        let decision
        for (const hook of hooksFor('PreToolUse', tool)) {
          const out = await hook({ hook_event_name: 'PreToolUse', tool_name: tool, tool_input: input, tool_use_id: `toolu_${i}`, ...provenance }, `toolu_${i}`, { signal })
          decision = out?.hookSpecificOutput?.permissionDecision ?? decision
        }
        if (decision === 'deny') { calls.push({ tool, by: 'hook', behavior: 'deny' }); continue }
        if (!options.canUseTool) { calls.push({ tool, by: 'none', behavior: 'allow' }); continue }
        const res = await options.canUseTool(tool, input, { signal, toolUseID: `toolu_${i}`, ...(server ? { mcpServer: server } : {}) })
        calls.push({ tool, by: 'callback', behavior: res.behavior })
      }
      yield { type: 'result', subtype: 'success', mock_calls: calls }
      while (!(await input.next()).done) { /* until stdin closes */ }
      return
    }
    if (scenario === 'elicitation') {
      const answers = []
      let inputDone = false
      for (const [i, { abortMs, afterClose, ...request }] of JSON.parse(process.env.MOCK_ELICITATIONS || '[]').entries()) {
        while (afterClose && !inputDone) inputDone = (await input.next()).done
        if (typeof options.onElicitation !== 'function') { answers.push('none'); continue }
        const ac = new AbortController()
        const timer = abortMs ? setTimeout(() => ac.abort(), abortMs) : null
        answers.push(await options.onElicitation(request, { signal: ac.signal, requestId: `req_${i}` }))
        clearTimeout(timer)
      }
      yield { type: 'result', subtype: 'success', mock_elicitations: answers }
      while (!inputDone) inputDone = (await input.next()).done
      return
    }
    if (scenario === 'echo') {
      let next = input.next()
      for (;;) {
        const got = await Promise.race([next, new Promise((resolve) => { emitted = () => resolve(null) })])
        while (setterLines.length) yield setterLines.shift()
        if (got === null) continue
        if (got.done) return
        yield { type: 'mock_echo', mock_input: got.value }
        next = input.next()
      }
    }
    if (scenario === 'context') {
      for (let turn = 0; ; turn++) {
        yield { type: 'result', subtype: 'success', mock_turn: turn }
        // The consumer pulled again: a control response sent meanwhile arrives.
        for (const answer of contextAnswers.splice(0)) answer(turn)
        if ((await input.next()).done) return
      }
    }
    if (scenario === 'capture-hold') {
      for (let turn = 0; ; turn++) {
        yield { type: 'result', subtype: 'success', mock_turn: turn, mock_calls: [...captureCalls] }
        const next = await input.next()
        const how = next.done ? 'reject' : next.value.message.content
        if (how === 'resolve' || how === 'reject') for (const settle of heldCaptures.splice(0)) settle(how)
        // The sidecar sees the answers before the next line, as from a real CLI.
        await new Promise((resolve) => setTimeout(resolve, 20))
        if (next.done) {
          yield { type: 'mock_calls', mock_calls: [...captureCalls] }
          return
        }
      }
    }
    if (scenario === 'after-close') {
      while (!(await input.next()).done) { /* drain follow-ups until stdin closes */ }
      yield await ask('Edit')
      return
    }
    yield await ask(process.env.MOCK_ASK_TOOL || 'Write')
    // Keep serving turns until the input stream ends.
    while (!(await input.next()).done) {
      yield { type: 'result', subtype: 'success' }
    }
  }

  const session = run()
  const afterSetter = JSON.parse(process.env.MOCK_SETTER_LINES || '{}')
  for (const name of ['setModel', 'applyFlagSettings', 'setPermissionMode']) {
    session[name] = async (...args) => {
      process.stderr.write(JSON.stringify({ mock_call: name, args }) + '\n')
      if (process.env.MOCK_RECONFIGURE_FAIL === name) throw new Error(`mock ${name} failed`)
      // Once the setter resolved and its caller went on (the reply is out).
      if (afterSetter[name]) setTimeout(() => { setterLines.push(...afterSetter[name]); emitted() }, 20)
    }
  }
  if (process.env.MOCK_MCP_STATUS) {
    session.mcpServerStatus = async () => {
      if (process.env.MOCK_OPTIONS_FILE) writeFileSync(process.env.MOCK_OPTIONS_FILE, JSON.stringify({ ...options, abortController: undefined }))
      if (process.env.MOCK_MCP_STATUS === 'fail') throw new Error('mock status failed\nsecond line')
      return JSON.parse(process.env.MOCK_MCP_STATUS)
    }
  }
  if (process.env.MOCK_SUPPORTED_MODELS) {
    session.supportedModels = async () => {
      if (process.env.MOCK_OPTIONS_FILE) writeFileSync(process.env.MOCK_OPTIONS_FILE, JSON.stringify({ ...options, abortController: undefined }))
      if (process.env.MOCK_SUPPORTED_MODELS === 'fail') throw new Error('mock model list failed\nsecond line')
      if (process.env.MOCK_SUPPORTED_MODELS === 'hang') return new Promise(() => {})
      return JSON.parse(process.env.MOCK_SUPPORTED_MODELS)
    }
  }
  if (process.env.MOCK_CONTEXT_PROBE) {
    const record = (line) => process.env.MOCK_CALLS_FILE && appendFileSync(process.env.MOCK_CALLS_FILE, JSON.stringify(line) + '\n')
    record({ method: 'query', options: Object.fromEntries(Object.entries(options).map(([k, v]) => [k, typeof v === 'function' ? 'function' : v])) })
    // Pulled here because the probe never iterates the session: shows whether the
    // prompt stream yields a message or just ends.
    input.next().then((r) => record({ method: 'prompt', done: r.done }), () => record({ method: 'prompt', done: 'threw' }))
    session.getContextUsage = async (opts) => {
      record({ method: 'getContextUsage', opts: opts ?? null })
      const answer = JSON.parse(process.env.MOCK_CONTEXT_PROBE)[options.model]
      if (answer === 'throw') throw new Error('mock context failed\nsecond line')
      if (answer === 'hang') return new Promise(() => {})
      return typeof answer === 'object' && answer !== null ? answer : { model: options.model, maxTokens: answer }
    }
    session.close = () => {
      record({ method: 'close' })
      if (process.env.MOCK_CLOSE_HANG === '1') setInterval(() => {}, 1000)
    }
  }
  if (scenario === 'interrupt') session.interrupt = async () => interrupt()
  if (scenario === 'bg-task') {
    session.stopTask = async (taskId) => {
      if (taskId !== 'bash-1') throw new Error(`no task ${taskId}`)
      stopBash()
    }
  }
  if (scenario === 'context') {
    session.getContextUsage = (opts) => {
      if (opts?.detail !== 'summary') return Promise.reject(new Error(`unexpected detail: ${opts?.detail}`))
      return new Promise((resolve) => contextAnswers.push((turn) => resolve(contextUsage(turn))))
    }
  }
  if (scenario === 'capture-hold') {
    session.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET = (opts) => holdCapture('usage', opts, { mock_usage: true })
    session.getContextUsage = (opts) => holdCapture('context', opts, contextUsage(0))
  }
  return session
}

// A getContextUsage() answer (SDK 0.3.319 shape), `messages` growing per turn.
function contextUsage(turn) {
  const row = { color: 'x', isFilled: true, categoryName: 'Messages', tokens: 1, percentage: 1, squareFullness: 1 }
  return {
    categories: [
      { id: 'system_prompt', name: 'System prompt', tokens: 3000, color: 'x', kind: 'used' },
      { id: 'system_tools', name: 'System tools', tokens: 12000, color: 'x', kind: 'used' },
      { id: 'mcp_tools', name: 'MCP tools', tokens: 9000, color: 'x', kind: 'used' },
      { id: 'mcp_tools_deferred', name: 'MCP tools (deferred)', tokens: 20000, color: 'x', kind: 'deferred', isDeferred: true },
      { id: 'memory_files', name: 'Memory files', tokens: 1500, color: 'x', kind: 'used' },
      { name: 'Legacy row', tokens: 7, color: 'x', kind: 'used' },
      { id: 'messages', name: 'Messages', tokens: 40000 + turn * 1000, color: 'x', kind: 'used' },
      { id: 'free_space', name: 'Free space', tokens: 100000, color: 'x', kind: 'free' },
    ],
    totalTokens: 65500 + turn * 1000,
    maxTokens: 200000,
    rawMaxTokens: 200000,
    percentage: 33,
    gridRows: [[row, row], [row]],
    model: 'claude-opus-5-5',
    memoryFiles: [
      { path: '/p/CLAUDE.md', type: 'Project', tokens: 1000 },
      { path: '/u/CLAUDE.md', type: 'User', tokens: 500 },
    ],
    mcpTools: [10, 900, 50, 4000, 300, 2000, 70].map((tokens, i) => ({ name: `mcp__s__t${i}`, serverName: 's', tokens, isLoaded: i !== 3 })),
    agents: [{ agentType: 'a', source: 'user', tokens: 5 }],
    skills: { totalSkills: 1, includedSkills: 1, tokens: 5, skillFrontmatter: [{ name: 'k', source: 'user', tokens: 5 }] },
    isAutoCompactEnabled: true,
    messageBreakdown: {
      toolCallTokens: 5000, toolResultTokens: 30000, attachmentTokens: 0, assistantMessageTokens: 3000, userMessageTokens: 2000,
      redirectedContextTokens: 0, unattributedTokens: 0, toolCallsByType: [], attachmentsByType: [],
    },
    apiUsage: null,
  }
}
