// A fake OpenAI Responses API for test-guard-cli.mjs: the model of a real
// codex app-server pointed at it with a custom model provider. No network, no
// login. It calls the tool named in the last user message, once, then says
// `done`:
//
//   CALL <server>/<tool> [json]   an MCP tool (namespace `mcp__<server>`)
//   CALL @<namespace>/<fn> [json] a built-in namespaced tool (`@multi_agent_v1/spawn_agent`)
//   CALL <function> [json]        a built-in function (e.g. `exec_command`)
//
// It records per request only the path, the tool names offered, the tool
// outputs it got back, which of the caller's `needles` the body holds and how
// often each occurs in its `input`, never the headers (codex sends its key
// there). With `overloadFirst: n` the first n model calls (after the first
// `overloadAfter`, default 0) fail as an overloaded OpenAI does, which
// codex-cli 0.179.0 turns into `serverOverloaded` (test-overload-real-codex.mjs).
import { createServer } from 'node:http'

// The names a request offers: `mcp__ok/ping` for a namespaced tool, the bare
// name for a plain function.
export function offeredTools(tools = []) {
  const names = []
  for (const t of tools) {
    if (t?.type === 'namespace' && Array.isArray(t.tools)) {
      for (const inner of t.tools) names.push(`${t.name}/${inner.name}`)
    } else if (typeof t?.name === 'string') {
      names.push(t.name)
    }
  }
  return names
}

// The function call the model makes for `input`, or null (say `done`): the
// last user message names one and no tool output came back since.
export function nextCall(input = []) {
  const lastUser = input.findLastIndex((i) => i?.type === 'message' && i.role === 'user')
  if (lastUser < 0) return null
  if (input.slice(lastUser + 1).some((i) => /_output$/.test(i?.type ?? ''))) return null
  const text = (input[lastUser].content ?? []).map((c) => c?.text ?? '').join('\n')
  const m = /^CALL (\S+)(?: (.+))?$/m.exec(text)
  if (!m) return null
  const [target, args = '{}'] = [m[1], m[2]]
  const slash = target.indexOf('/')
  const call = { type: 'function_call', call_id: `call_${Math.random().toString(36).slice(2)}`, arguments: args }
  if (slash < 0) return { ...call, name: target }
  const ns = target.slice(0, slash)
  return { ...call, namespace: ns.startsWith('@') ? ns.slice(1) : `mcp__${ns}`, name: target.slice(slash + 1) }
}

// The tool outputs `input` carries, shortened: what the model was told.
export function toolOutputs(input = []) {
  return input.filter((i) => /_output$/.test(i?.type ?? '')).map((i) => String(typeof i.output === 'string' ? i.output : JSON.stringify(i.output)).slice(0, 200))
}

// Every string inside a parsed request body (instructions, message texts, …).
function strings(v, out = []) {
  if (typeof v === 'string') out.push(v)
  else if (v && typeof v === 'object') for (const x of Object.values(v)) strings(x, out)
  return out
}

const sse = (res, type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`)

// Starts the API on 127.0.0.1. `api.requests`: `{ path, offered, outputs, found }` per
// call, `found` being the `needles` some string of the body contains; a model
// call adds `served` ('overloaded' | 'ok') and `counts` (needle → occurrences in
// its `input`); `api.baseUrl`: the provider's `base_url`.
export async function startResponsesApi({ needles = [], overloadFirst = 0, overloadAfter = 0 } = {}) {
  const requests = []
  let calls = 0
  const server = createServer((req, res) => {
    let body = ''
    req.on('data', (c) => { body += c })
    req.on('end', () => {
      const path = req.url.split('?')[0]
      if (req.method !== 'POST' || !path.endsWith('/responses')) {
        requests.push({ path, offered: [], outputs: [], found: [] })
        res.writeHead(200, { 'content-type': 'application/json' }).end(path.endsWith('/models') ? '{"data":[],"models":[]}' : '{}')
        return
      }
      let parsed = {}
      try { parsed = JSON.parse(body) } catch { /* answered as text */ }
      const texts = strings(parsed)
      const input = JSON.stringify(parsed.input ?? [])
      const n = calls++ - overloadAfter
      const served = n >= 0 && n < overloadFirst ? 'overloaded' : 'ok'
      requests.push({
        path, offered: offeredTools(parsed.tools), outputs: toolOutputs(parsed.input), found: needles.filter((n) => texts.some((t) => t.includes(n))),
        served, counts: Object.fromEntries(needles.map((n) => [n, input.split(n).length - 1])),
      })
      const id = `resp_${requests.length}`
      if (served === 'overloaded') {
        res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' })
        sse(res, 'response.created', { response: { id } })
        sse(res, 'response.failed', { response: { id, status: 'failed', error: { code: 'server_is_overloaded', message: 'Our servers are currently overloaded.' } } })
        res.end()
        return
      }
      const call = nextCall(parsed.input)
      const item = call
        ? { id: `fc_${requests.length}`, ...call }
        : { type: 'message', id: `msg_${requests.length}`, role: 'assistant', content: [{ type: 'output_text', text: 'done', annotations: [] }] }
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' })
      sse(res, 'response.created', { response: { id } })
      sse(res, 'response.output_item.done', { output_index: 0, item })
      sse(res, 'response.completed', {
        response: { id, usage: { input_tokens: 1, input_tokens_details: { cached_tokens: 0 }, output_tokens: 1, output_tokens_details: { reasoning_tokens: 0 }, total_tokens: 2 } },
      })
      res.end()
    })
  })
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  return {
    requests,
    baseUrl: `http://127.0.0.1:${server.address().port}/v1`,
    close: () => new Promise((r) => { server.closeAllConnections?.(); server.close(() => r()) }),
  }
}
