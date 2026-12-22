// A Codex async question (`request_user_input_async`, sidecar-codex/async-question.mjs):
// the log line's `async_question`, the reply the card sends and the card's
// state. The tool returns before the user answers, so the answer is an
// ordinary user message; it opens with a quote of the question, which is how a
// reopened log tells the card's answer from any other message (answered vs
// expired) without a marker line. Kept free of Vue / `@/` imports so it can be
// unit-tested with `node --test`.

export interface AsyncQuestionItem {
  title: string
  options: string[]
}

export interface AsyncQuestion {
  questions: AsyncQuestionItem[]
}

export type QuestionCardState = { state: 'open' } | { state: 'answered'; answer: string } | { state: 'expired' }

/** `message.async_question` when every question has a title and at least one option; else null (plain text). */
export function asyncQuestionOf(raw: unknown): AsyncQuestion | null {
  const list = raw && typeof raw === 'object' ? (raw as { questions?: unknown }).questions : undefined
  if (!Array.isArray(list) || !list.length) return null
  const questions: AsyncQuestionItem[] = []
  for (const q of list) {
    const o = q && typeof q === 'object' ? (q as Record<string, unknown>) : {}
    const title = typeof o.title === 'string' ? o.title.trim() : ''
    const options = Array.isArray(o.options)
      ? o.options.filter((x): x is string => typeof x === 'string').map((x) => x.trim()).filter(Boolean)
      : []
    if (!title || !options.length) return null
    questions.push({ title, options })
  }
  return { questions }
}

// One question: its lines quoted. Several: one numbered line each.
function questionQuote(q: AsyncQuestion): string {
  if (q.questions.length === 1) return q.questions[0].title.split('\n').map((l) => `> ${l}`).join('\n')
  return q.questions.map((x, k) => `> ${k + 1}. ${x.title.replace(/\s*\n\s*/g, ' ')}`).join('\n')
}

/** Every question has a non-blank answer. */
export function canSubmit(q: AsyncQuestion, answers: readonly string[]): boolean {
  return q.questions.every((_, k) => !!answers[k]?.trim())
}

/** The message a card sends: the question quoted, then the answer (numbered in question order when several). */
export function answerMessage(q: AsyncQuestion, answers: readonly string[]): string {
  const a = q.questions.map((_, k) => (answers[k] ?? '').trim())
  const body = a.length === 1 ? a[0] : a.map((x, k) => `${k + 1}. ${x}`).join('\n')
  return `${questionQuote(q)}\n\n${body}`
}

/** The answer in a user message the card sent (after the quote), or null when it is another message. */
export function answerOf(q: AsyncQuestion, text: string): string | null {
  const head = `${questionQuote(q)}\n\n`
  return text.startsWith(head) ? text.slice(head.length).trim() : null
}

/**
 * The card of the question at `at`: the first user message after it decides
 * (its answer, or any other message: expired); with none yet it is open while
 * the session can take a message (`canSend`).
 */
export function questionCardState(
  entries: readonly { kind: string; text?: string; question?: AsyncQuestion }[],
  at: number,
  canSend: boolean,
): QuestionCardState {
  const q = entries[at]?.question
  if (!q) return { state: 'expired' }
  for (let i = at + 1; i < entries.length; i++) {
    if (entries[i].kind !== 'user') continue
    const answer = answerOf(q, entries[i].text ?? '')
    return answer === null ? { state: 'expired' } : { state: 'answered', answer }
  }
  return canSend ? { state: 'open' } : { state: 'expired' }
}

/** How an answer goes: into the running turn (steer) when Steer is on, else as a new message. */
export function answerRoute(turnBusy: boolean, steerOn: boolean): 'steer' | 'message' {
  return turnBusy && steerOn ? 'steer' : 'message'
}
