// What an error boundary (components/ErrorBoundary.vue) takes over for.
//
// Vue hands `onErrorCaptured` an `info` naming where the error was thrown: a
// readable label in dev ("render function"), an error-reference URL ending in
// the code in production (".../#runtime-1"). Only errors that leave a pane
// unable to render swap it for the card; one from a click handler, a watcher
// or a lifecycle hook leaves the pane usable and goes on to the app's
// errorHandler (lib/globalErrors), which only logs it.

const FATAL = new Set([
  '0', 'setup function',
  '1', 'render function',
  '13', 'async component loader',
])

const PROD_PREFIX = 'https://vuejs.org/error-reference/#runtime-'
const SHORT_PREFIX = 'runtime-'

/** True for an error that breaks rendering (setup / render / a lazy chunk failing to load). */
export function isFatalRenderError(info: string | null | undefined): boolean {
  if (!info) return false
  if (info.startsWith(PROD_PREFIX)) return FATAL.has(info.slice(PROD_PREFIX.length))
  if (info.startsWith(SHORT_PREFIX)) return FATAL.has(info.slice(SHORT_PREFIX.length))
  return FATAL.has(info)
}

/** A short, single-line description of a thrown value. */
export function describeError(err: unknown): string {
  return oneLine(rawDescription(err))
}

function rawDescription(err: unknown): string {
  if (err instanceof Error) return err.message || err.name
  if (typeof err === 'string') return err
  if (err === null || (typeof err !== 'object' && typeof err !== 'function')) return String(err)
  // Any other thrown value is named by its tag only: its fields may hold props,
  // file contents or tokens, which must not reach the card or the log.
  const name = (err as { constructor?: { name?: unknown } }).constructor?.name
  return `[object ${typeof name === 'string' && name ? name : 'Object'}]`
}

function oneLine(text: string): string {
  return text.replace(/\s*[\r\n]+\s*/g, ' ').trim()
}
