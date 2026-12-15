import { randomUUID } from 'node:crypto'

const positive = (n) => Number.isSafeInteger(n) && n > 0 ? n : null
const field = (obj, camel, snake) => Object.hasOwn(obj, camel) ? obj[camel] : obj[snake]

function requestTokens(usage) {
  if (!usage || typeof usage !== 'object') return null
  const last = field(usage, 'last', 'last_token_usage')
  // Older flat updates are request breakdowns only without a cumulative envelope.
  const request = last === undefined && !('total' in usage || 'total_token_usage' in usage) ? usage : last
  if (!request || typeof request !== 'object') return null
  const total = field(request, 'totalTokens', 'total_tokens')
  if (total !== undefined) return positive(total)
  // Input includes cached tokens, output includes reasoning.
  const input = field(request, 'inputTokens', 'input_tokens')
  const output = field(request, 'outputTokens', 'output_tokens')
  if ([input, output].some((n) => n !== undefined && (!Number.isSafeInteger(n) || n < 0))) return null
  return positive((input ?? 0) + (output ?? 0))
}

const turnOf = (p) => p.turn?.id ?? p.turnId ?? p.turn_id ?? null
const text = (s) => typeof s === 'string' && s.trim() ? s : null

// One producer per process. Bind the RPC reply synchronously because notifications
// can follow it in the very same stdout read, before await request() resumes.
export function createContextUsage(out) {
  const streamId = randomUUID()
  let seq = 0
  let currentReply = null
  let accepted = false
  let threadId, turnId, model, own
  let compact, held
  const retired = new Set()

  function emit(phase, totalTokens = null, maxTokens = null) {
    out({ type: '_puppeteer_context_usage', threadId, model, streamId, seq: ++seq, turnId, phase, totalTokens, maxTokens })
  }

  // A turn bound without an id (an id-less update first) takes the id codex names later.
  function bind(id) {
    if (turnId !== undefined && (turnId !== null || id == null)) return id == null || turnId === id
    if (id != null && !text(id)) return false
    turnId = text(id)
    emit('scope')
    return true
  }

  function matches(p, canBind = false) {
    if (!currentReply || !accepted) return false
    const id = turnOf(p)
    // /compact may reply with {} and send no turn/started. A named usage
    // notification alone cannot identify a new turn (it could be replay).
    if (turnId == null && id != null && (!canBind || retired.has(id))) return false
    return bind(id)
  }

  function boundary() {
    out({ type: 'system', subtype: 'compact_boundary', compact_metadata: { trigger: 'auto' },
      contextStreamId: streamId, seq: ++seq, threadId, turnId })
    for (const [count, limit] of held) emit('sample', count, limit)
    held = []
    compact.done = true
  }

  return {
    streamId,
    get model() { return model },
    // Capture the exact RPC to ignore late replies after a retry or completion.
    start(method, params, initialized) {
      if (!['turn/start', 'thread/compact/start', 'review/start'].includes(method)) return
      accepted = false
      turnId = own = undefined
      compact = null
      held = []
      threadId = params.threadId
      model = text(params.model) || text(params.collaborationMode?.settings?.model) || text(initialized)
      const reply = (msg) => {
        if (currentReply !== reply || msg.error) return
        accepted = true
        own = turnOf(msg.result ?? {})
        // The reply names the attempt's own turn: a turn/started that bound
        // another id before it was stale.
        if (own && turnId && turnId !== own) {
          retired.add(turnId)
          turnId = undefined
        }
        if (own) bind(own)
      }
      currentReply = reply
      return reply
    },
    started(p) {
      const id = turnOf(p)
      if (!currentReply || turnId != null || retired.has(id)) return
      accepted = true
      if (id) bind(id)
    },
    sample(p, usage) {
      if ([p.model, usage?.model].some((m) => m != null && m !== model) || !matches(p)) return
      const count = requestTokens(usage)
      const limit = positive(usage?.modelContextWindow ?? usage?.model_context_window)
      if (count === null && limit === null) return
      if (compact && !compact.done) held.push([count, limit])
      else emit('sample', count, limit)
    },
    compact(p, starting = false) {
      if ((p.model != null && p.model !== model) || !matches(p, true)) return
      const id = p.item?.id
      if (!compact || (id && id !== compact.id && (starting || compact.id))) compact = { id }
      if (compact.done) return
      if (starting) out({ type: 'system', subtype: 'status', status: 'compacting' })
      else boundary()
    },
    // Whether an own-thread turn/completed ends the turn in flight: any but a
    // late one, naming a turn that is over or another than the start reply named.
    // Until the reply names one, only a retired id is refused: a stale start may
    // have bound the meter, and its binding never holds the turn open.
    complete(p) {
      const id = turnOf(p)
      const current = !!currentReply && (turnId === id || own === id)
      if (id != null && !current && (retired.has(id) || own)) return false
      if (matches(p, true)) {
        if (compact && !compact.done) boundary()
        if (turnId) retired.add(turnId)
      }
      if (id != null) retired.add(id)
      currentReply = null
      return true
    },
    cancel() { currentReply = null },
  }
}
