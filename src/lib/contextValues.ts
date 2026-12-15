// What counts as a usable field in a context measurement, for both engines'
// records. One copy, so Claude and Codex cannot drift apart; the host applies
// the same rule before it streams a record (`context_usage.rs`, `id` / `positive`).

/** A non-blank string: a model, thread or stream ID. */
export const id = (value: unknown) => typeof value === 'string' && value.trim().length > 0 ? value : null

/** A positive safe integer: a token count or a window size. */
export const count = (value: unknown) =>
  typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : null
