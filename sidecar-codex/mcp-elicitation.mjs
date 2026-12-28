// Codex MCP elicitations (`mcpServer/elicitation/request`) in the shapes the
// broker and the permission modal read: the form questions and their answers,
// the transcript tool_use and the "allow always" key. Pure: main.mjs emits them.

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

export function pickString(obj, keys) {
  for (const key of keys) {
    const value = obj?.[key]
    if (typeof value === 'string' && value.trim()) return value.trim()
  }
  return ''
}

export function mcpToolUseId(rpcReqId) {
  return `mcp_${String(rpcReqId).replace(/[^A-Za-z0-9_-]/g, '_')}`
}

export function mcpDisplayName(params, fallback) {
  return pickString(params, ['displayName', 'toolDisplayName', 'toolTitle', 'title', 'toolName', 'name']) || fallback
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

// Stable key for Puppeteer's "allow always" / "deny always" store. Codex's
// `mcpServer/elicitation/request` carries only `serverName` — there is no
// `toolName` in the app-server v2 protocol — so the finest grain we can offer
// is PER SERVER (`mcp__pms`). Returning a bare `MCP` here is what used to make
// the prompt unrememberable, so every MCP request asked again forever.
// `toolName` is still honored when a future codex build starts sending it.
export function mcpPermissionToolName(params, server) {
  const serverKey = mcpToolKeyPart(server, '')
  if (!serverKey) return 'MCP'
  const tool = pickString(params, ['toolName', 'name'])
  if (!tool) return `mcp__${serverKey}`
  return `mcp__${serverKey}__${mcpToolKeyPart(tool, 'request')}`
}

// The card of a non-form request: a `url` one (a sign-in page) or a form with
// no fields (a confirmation). A url card is `once_only`, never a standing
// "Always": a remembered allow of the server would accept a sign-in nobody saw.
export function mcpRequestPrompt(params, server) {
  return {
    tool_name: mcpPermissionToolName(params, server),
    tool_input: {
      serverName: server,
      toolName: pickString(params, ['toolName', 'name']) || undefined,
      mode: params?.mode,
      message: params?.message,
      url: params?.url,
    },
    title: `${server} requests permission`,
    description: params?.message || 'Allow this MCP request to continue?',
    display_name: 'MCP request',
    once_only: params?.mode === 'url',
  }
}

export function mcpServerDisplayName(params, server) {
  return pickString(params, ['serverDisplayName', 'serverTitle']) || server
}

export function mcpTranscriptInput(params, server, questions = []) {
  const schema = params?.requestedSchema
  const fields = schema?.properties && typeof schema.properties === 'object'
    ? Object.keys(schema.properties)
    : []
  return {
    serverName: server,
    mode: params?.mode,
    message: params?.message,
    url: params?.url,
    toolName: pickString(params, ['toolName', 'name']) || undefined,
    ...(fields.length ? { fields } : {}),
    ...(questions.length
      ? {
          questions: questions.map((q) => ({
            header: q.header,
            question: q.question,
            options: q.options.map((o) => o.label),
          })),
        }
      : {}),
  }
}
