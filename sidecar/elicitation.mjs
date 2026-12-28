// MCP elicitation for the Claude sidecar (SDK `Options.onElicitation`).
//
// An MCP server can ask the user for input mid-tool-call (`elicitation/create`).
// Without a handler the SDK declines every such request on its own. This module
// shows it through the permission channel the sidecar already has, with the
// same payload the Codex sidecar sends, so the broker, the desktop card and the
// remote controller handle both engines alike:
//
//   OUT { type: "_puppeteer_permission_request", requestId, tool_name, tool_input,
//         tool_use_id: null, title, description, display_name, agent_id: null }
//     form with fields → tool_name "AskUserQuestion",
//                        tool_input { questions, mcp: { serverName, message, mode } }
//     url              → tool_name "MCP" (never rememberable: a standing allow would
//                        accept a sign-in URL nobody saw),
//                        tool_input { serverName, mode, message, url, elicitationId }
//     form, no fields  → as url, with tool_name "mcp__<server>" (a confirmation; the
//                        Codex key, so it can be remembered per server)
//     Both non-form cards keep the title "<server> requests permission"; the
//     server's own displayName / title go into the description.
//   IN  { type: "permission_response", requestId, decision, answers? } (the
//       existing stdin case settles the waiter; `origin` does not matter here)
//   OUT { type: "_puppeteer_permission_cancelled", requestId, level, text } when the
//       CLI withdraws the request (signal aborts) or the input closes meanwhile.
//
// Result to the SDK (MCP ElicitResult), never null (null leaves the request open):
//   allow → accept (+ content for a form) · deny / input closed → decline ·
//   withdrawn → cancel. A confirmation is answered without asking in Bypass
//   (accept) and Auto (decline), like the Codex sidecar; a form or url always asks.
//
// The schema → questions and answers → content mapping is copied from
// sidecar-codex/mcp-elicitation.mjs (elicitationQuestions and friends): each
// sidecar ships as its own directory, so one cannot import the other. Answers
// are never logged: a form may carry personal data.

import { randomUUID } from 'node:crypto'

function enumOptions(schema) {
  if (Array.isArray(schema?.enum)) {
    return schema.enum.map((v) => ({ label: String(v), description: '' }))
  }
  if (Array.isArray(schema?.oneOf)) {
    return schema.oneOf.map((opt) => ({
      label: String(opt?.const ?? opt?.title ?? ''),
      description: String(opt?.description ?? opt?.title ?? ''),
    })).filter((opt) => opt.label)
  }
  // An MCP multi-select lists its choices under `items`: `enum`, or `anyOf`
  // of { const, title } (read like `oneOf`).
  if (schema?.type === 'array' && schema.items && typeof schema.items === 'object') {
    return enumOptions(Array.isArray(schema.items.anyOf) ? { oneOf: schema.items.anyOf } : schema.items)
  }
  return []
}

// One AskUserQuestion question per schema property; `answerKeys` maps each
// question text back to its property for the answer.
export function elicitationQuestions(params) {
  const schema = params?.requestedSchema
  const props = schema?.properties && typeof schema.properties === 'object' ? schema.properties : {}
  const required = new Set(Array.isArray(schema?.required) ? schema.required : [])
  const questions = []
  const answerKeys = {}

  for (const [key, prop] of Object.entries(props)) {
    if (!prop || typeof prop !== 'object') continue
    const title = String(prop.title || key)
    let question = title
    if (answerKeys[question]) question = `${title} (${key})`
    const options = enumOptions(prop)
    if (prop.type === 'boolean' && !options.length) {
      options.push(
        { label: 'true', description: 'Yes' },
        { label: 'false', description: 'No' },
      )
    }
    questions.push({
      header: `${params?.serverName || 'MCP'}${required.has(key) ? ' · required' : ''}`,
      question,
      multiSelect: prop.type === 'array',
      options,
    })
    answerKeys[question] = { key, type: prop.type, labels: options.map((o) => o.label) }
  }
  return { questions, answerKeys }
}

// The card joins a multi-select's picks with ", " (its "Other" text last), and a
// label may hold ", " itself: known labels come off the front first, longest
// first; only the rest is split on commas.
function splitPicks(text, labels = [], chosen) {
  let rest = String(text).trim()
  // The desktop card also sends its picks as a list, exact even when a label
  // holds ", ". Taken only when every pick is a label and the text starts with
  // them; anything else (the phone, an older desktop) is split as below, and
  // so is the "Other" text left after the picks (it may name a label too).
  if (Array.isArray(chosen) && chosen.every((c) => typeof c === 'string' && labels.includes(c))) {
    const head = chosen.join(', ')
    if (!chosen.length || rest === head || rest.startsWith(`${head}, `)) {
      const otherText = chosen.length ? rest.slice(head.length + 2) : rest
      return [...chosen, ...splitPicks(otherText, labels)]
    }
  }
  const known = labels.filter(Boolean).sort((a, b) => b.length - a.length)
  const picks = []
  for (let hit; (hit = known.find((l) => rest === l || rest.startsWith(`${l}, `)));) {
    picks.push(hit)
    rest = rest.slice(hit.length + 2)
  }
  return [...picks, ...rest.split(',').map((v) => v.trim()).filter(Boolean)]
}

// The card answers in text (multi-select joined with ", "); the schema wants typed values.
function coerceElicitationAnswer(value, type, labels, chosen) {
  if (type === 'boolean') return String(value).trim().toLowerCase() === 'true'
  if (type === 'number' || type === 'integer') {
    const n = Number(value)
    return Number.isFinite(n) ? n : value
  }
  if (type === 'array') {
    return splitPicks(value, labels, chosen)
  }
  return value
}

export function elicitationContentFromAnswers(answers, answerKeys, picks) {
  const content = {}
  for (const [question, value] of Object.entries(answers || {})) {
    const meta = answerKeys?.[question]
    if (!meta) continue
    const chosen = Object.hasOwn(Object(picks), question) ? picks[question] : undefined
    content[meta.key] = coerceElicitationAnswer(value, meta.type, meta.labels, chosen)
  }
  return content
}

function mcpToolKeyPart(value, fallback) {
  const clean = String(value ?? '')
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '_')
    .replace(/^_+|_+$/g, '')
    .slice(0, 80)
  return clean || fallback
}

// Bypass and Auto promise no prompts: a confirmation is accepted / declined.
// Null: the mode asks the user.
function confirmationForMode(mode) {
  if (mode === 'bypassPermissions') return true
  if (mode === 'auto') return false
  return null
}

// What a withdrawn request's waiter settles with (a broker answer never can).
const WITHDRAWN = Symbol('withdrawn')

// Builds the `onElicitation` callback. `pending` is the sidecar's permission
// waiter map (requestId → resolve): its stdin `permission_response` case answers
// a request, and its input-close sweep declines an open one, as for canUseTool.
// `closed` says no answer can arrive any more; stdin ending is what makes the
// sidecar's own flag true during a session (read here so main.mjs, over the
// size cap, only needs the one wiring line). `mode` may be a getter: a live
// session can change its mode (reconfigure.mjs).
export function onElicitation(mode, pending, send, closed = () => process.stdin.readableEnded) {
  return async (req, { signal } = {}) => {
    const server = req?.serverName || 'MCP server'
    const isUrl = req?.mode === 'url'
    const { questions, answerKeys } = isUrl ? { questions: [] } : elicitationQuestions(req)
    const isForm = questions.length > 0
    if (!isForm && !isUrl) {
      const decided = confirmationForMode(typeof mode === 'function' ? mode() : mode)
      if (decided !== null) {
        send({ type: '_puppeteer_log', level: 'info', text: decided
          ? `${server} MCP request was accepted: Bypass permissions.`
          : `${server} MCP request was declined: Auto mode does not ask.` })
        return { action: decided ? 'accept' : 'decline' }
      }
    }
    if (closed()) {
      send({ type: '_puppeteer_log', level: 'warn', text: `⚠ ${server} MCP request was declined: the session can no longer receive answers.` })
      return { action: 'decline' }
    }

    const requestId = randomUUID()
    const serverKey = mcpToolKeyPart(server, '')
    // This card names no server anywhere else, so the server's own labels go in
    // the description and the fixed title keeps saying who asks.
    const labels = [req?.displayName, req?.title].filter(Boolean).join(' · ')
    const card = isForm
      ? {
          tool_name: 'AskUserQuestion',
          tool_input: { questions, mcp: { serverName: server, message: req.message, mode: req.mode } },
          title: req.title || `${server} requests input`,
          description: req.message,
          display_name: req.displayName || 'MCP input',
        }
      : {
          tool_name: isUrl || !serverKey ? 'MCP' : `mcp__${serverKey}`,
          tool_input: { serverName: server, mode: req?.mode, message: req?.message, url: req?.url, elicitationId: req?.elicitationId },
          title: `${server} requests permission`,
          description: [labels, req?.message].filter(Boolean).join(' — ') || 'Allow this MCP request to continue?',
          display_name: 'MCP request',
        }
    send({ type: '_puppeteer_permission_request', requestId, ...card, tool_use_id: null, agent_id: null })

    const answer = await new Promise((resolve) => {
      pending.set(requestId, resolve)
      if (!signal) return
      // The CLI withdrew it (turn interrupted, server gave up): settle it here
      // and drop the card everywhere.
      const onAbort = () => {
        if (pending.get(requestId) !== resolve) return // already answered
        pending.delete(requestId)
        resolve(WITHDRAWN)
        send({ type: '_puppeteer_permission_cancelled', requestId, level: 'info', text: `MCP request from ${server} was withdrawn.` })
      }
      if (signal.aborted) onAbort()
      else signal.addEventListener('abort', onAbort, { once: true })
    })
    if (answer === WITHDRAWN) return { action: 'cancel' }
    if (answer?.decision !== 'allow') return { action: 'decline' }
    return isForm ? { action: 'accept', content: elicitationContentFromAnswers(answer.answers, answerKeys, answer.picks) } : { action: 'accept' }
  }
}
