// Codex MCP elicitations (`mcpServer/elicitation/request`) in the shapes the
// broker and the permission modal read: the form questions and their answers,
// the transcript tool_use and the "allow always" key. Pure: index.mjs emits them.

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
    answerKeys[question] = { key, type: prop.type }
  }
  return { questions, answerKeys }
}

function coerceElicitationAnswer(value, type) {
  if (type === 'boolean') return String(value).trim().toLowerCase() === 'true'
  if (type === 'number' || type === 'integer') {
    const n = Number(value)
    return Number.isFinite(n) ? n : value
  }
  if (type === 'array') {
    return String(value).split(',').map((v) => v.trim()).filter(Boolean)
  }
  return value
}

export function elicitationContentFromAnswers(answers, answerKeys) {
  const content = {}
  for (const [question, value] of Object.entries(answers || {})) {
    const meta = answerKeys?.[question]
    if (!meta) continue
    content[meta.key] = coerceElicitationAnswer(value, meta.type)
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
