// The text of the `_puppeteer_error` line the sidecar sends when a session throws.
//
// The SDK throws "Claude Code returned an error result: …" after the turn's
// `result` line already carried the failure, so the stack only repeats it and
// points into minified SDK code: send the message alone. Any other error is our
// own or the SDK's bug, where the stack is the only clue: keep it.

export const ERROR_RESULT_PREFIX = 'Claude Code returned an error result:'

export function errorText(err) {
  if (typeof err?.message === 'string' && err.message.startsWith(ERROR_RESULT_PREFIX)) return err.message
  return String(err && err.stack ? err.stack : err)
}
