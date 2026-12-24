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
  let compact, held, waiting, early, deferred, naming, compactCall
  const retired = new Set()

  // A turn bound from turn/started or thread/compacted before a reply named it
  // may be another turn's: its readings and boundaries wait until the reply, or
  // the turn's own completion, confirms it. Its scope is harmless either way.
  function send(record) {
    const release = () => out({ ...record, seq: ++seq })
    release.boundary = record.subtype === 'compact_boundary'
    if (record.phase !== 'scope' && turnId != null && turnId !== own) waiting.push(release)
    else release()
  }

  // A /compact attempt (its {} reply names no turn) did compact the thread
  // whichever turn it bound, so its boundaries outlive a mismatch: only its
  // readings are dropped.
  function settle(confirmed, boundaries = false) {
    const records = waiting
    waiting = []
    for (const release of records) if (confirmed || (boundaries && release.boundary)) release()
  }

  function emit(phase, totalTokens = null, maxTokens = null) {
    send({ type: '_puppeteer_context_usage', threadId, model, streamId, seq: null, turnId, phase, totalTokens, maxTokens })
  }

  // A turn bound without an id (an id-less update first) takes the id codex names later.
  function bind(id, compacting = false) {
    if (turnId !== undefined && (turnId !== null || id == null)) return id == null || turnId === id
    if (id != null && !text(id)) return false
    turnId = text(id)
    emit('scope')
    // A reading named this turn before anything bound it. A compaction's
    // reading counts after its boundary.
    if (early?.[0] === turnId) {
      if (compacting) held.push(early[1])
      else emit('sample', ...early[1])
    }
    early = null
    return true
  }

  function matches(p, canBind = false, compacting = false) {
    if (!currentReply || !accepted) return false
    const id = turnOf(p)
    // /compact may reply with {} and send no turn/started. A named usage
    // notification alone cannot identify a new turn (it could be replay).
    if (turnId == null && id != null && (!canBind || retired.has(id))) return false
    return bind(id, compacting)
  }

  function boundary() {
    send({ type: 'system', subtype: 'compact_boundary', compact_metadata: { trigger: 'auto' },
      contextStreamId: streamId, seq: null, threadId, turnId })
    for (const [count, limit] of held) emit('sample', count, limit)
    held = []
    compact.done = true
  }

  // A turn/completed that ends the attempt; returns its params.
  function end(p) {
    const id = turnOf(p)
    const mine = matches(p, true)
    // A /compact attempt compacted the thread even if its completion names
    // another turn: an unfinished compaction still gets its boundary. Any
    // other attempt whose reply named no turn may have bound a stale one.
    const kept = own === null && compactCall
    if ((mine || kept) && compact && !compact.done) boundary()
    settle(mine && own === null, kept)
    if (turnId) retired.add(turnId)
    if (id != null) retired.add(id)
    currentReply = null
    return p
  }

  return {
    streamId,
    get model() { return model },
    // Capture the exact RPC to ignore late replies after a retry or completion.
    start(method, params, initialized) {
      if (!['turn/start', 'thread/compact/start', 'review/start'].includes(method)) return
      accepted = false
      turnId = own = undefined
      compact = early = null
      held = []
      waiting = []
      deferred = []
      naming = method === 'turn/start'
      compactCall = method === 'thread/compact/start'
      threadId = params.threadId
      model = text(params.model) || text(params.collaborationMode?.settings?.model) || text(initialized)
      // Returns the params of a held turn/completed that the reply shows ended
      // the attempt: the caller ends the turn with them.
      const reply = (msg) => {
        const id = msg.error ? null : turnOf(msg.result ?? {})
        // A reply after its attempt ended (a completion came first) names a
        // turn that is over: its own completion must not end another.
        if (currentReply !== reply) {
          if (id) retired.add(id)
          return
        }
        // A refused start, or one whose reply names no turn, cannot tell which
        // turn a held completion was: it ends the attempt, as unheld it would have.
        if (!id && deferred.length) return end(deferred[0])
        if (msg.error) {
          // No reply is left to tell a later completion by: it ends the turn.
          naming = false
          return
        }
        accepted = true
        own = id
        if (!own) return
        // The reply names the attempt's own turn: a turn/started that bound
        // another id before it was stale, and so was all it measured.
        if (turnId && turnId !== own) {
          retired.add(turnId)
          turnId = undefined
          compact = null
          held = []
        }
        settle(turnId === own)
        bind(own)
        const ended = deferred.find((p) => turnOf(p) === own)
        deferred = []
        if (ended) return end(ended)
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
      if ([p.model, usage?.model].some((m) => m != null && m !== model)) return
      const reading = [requestTokens(usage), positive(usage?.modelContextWindow ?? usage?.model_context_window)]
      const id = turnOf(p)
      if (!matches(p)) {
        // A /compact that replies {} may report its reading before
        // thread/compacted names the turn. Keep the last one for that turn.
        if (currentReply && accepted && turnId === undefined && id != null && reading.some((n) => n !== null)) early = [id, reading]
        return
      }
      if (reading.every((n) => n === null)) return
      if (compact && !compact.done) held.push(reading)
      else emit('sample', ...reading)
    },
    compact(p, starting = false) {
      if ((p.model != null && p.model !== model) || !matches(p, true, true)) return
      const id = p.item?.id
      if (!compact || (id && id !== compact.id && (starting || compact.id))) compact = { id }
      if (compact.done) return
      if (starting) out({ type: 'system', subtype: 'status', status: 'compacting' })
      else boundary()
    },
    // Whether an own-thread turn/completed ends the turn in flight: any but a
    // late one, naming a turn that is over or another than the start reply named.
    // Until the reply names one, only a retired id is refused: a stale start may
    // have bound the meter, and its binding never holds the turn open. Ending on
    // a completion naming another id treats that binding as stale: what it
    // measured is dropped, and its id retired so it cannot end a turn twice.
    // Only an attempt whose reply named no turn is confirmed by its completion:
    // a turn/start one waits for its reply, even if the bound turn ends first.
    // Before a turn/start reply, a completion naming another turn than the bound
    // one is either the attempt's own (the binding stale) or a stale one: it is
    // held, and the reply decides (see start).
    complete(p) {
      const id = turnOf(p)
      const current = !!currentReply && (turnId === id || own === id)
      if (id != null && !current && (retired.has(id) || own)) return false
      if (naming && own === undefined && currentReply && id != null && turnId != null && !current) {
        deferred.push(p)
        return false
      }
      end(p)
      return true
    },
    cancel() { currentReply = null },
  }
}
