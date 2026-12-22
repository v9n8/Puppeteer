// Codex's `request_user_input_async` tool returns `{"accepted":true}` at once
// and its question reaches the app only as an `agentMessage` item marked
// `delivery: "async"` with `questions: [{ title, options }]`, which Codex also
// tags `phase: "final_answer"`. Shown with that phase, the question read as
// the turn's answer and offered nothing to click. The log line instead keeps
// the text and carries the questions as `async_question`, so the frontend can
// draw a card; the reply is an ordinary user message (steer or follow-up).
// index.mjs only bridges: emitItem spreads `agentMessageMeta(item)` into the
// assistant message.

const labels = (options) =>
  Array.isArray(options) ? options.filter((o) => typeof o === 'string').map((o) => o.trim()).filter(Boolean) : []

/**
 * The questions of an async `agentMessage`, `[{ title, options }]`, or null
 * when the item is not one or any question lacks a title or an option.
 */
export function asyncQuestions(item) {
  if (item?.delivery !== 'async' || !Array.isArray(item.questions) || !item.questions.length) return null
  const out = []
  for (const q of item.questions) {
    const title = typeof q?.title === 'string' ? q.title.trim() : ''
    const options = labels(q?.options)
    if (!title || !options.length) return null
    out.push({ title, options })
  }
  return out
}

/**
 * The fields an `agentMessage` adds to its assistant message: Codex's `phase`
 * for an ordinary one; for an async question its `async_question` and never
 * the phase (one not recognised stays plain text).
 */
export function agentMessageMeta(item) {
  if (item?.delivery === 'async') {
    const questions = asyncQuestions(item)
    return questions ? { async_question: { questions } } : {}
  }
  return typeof item?.phase === 'string' && item.phase ? { phase: item.phase } : {}
}
