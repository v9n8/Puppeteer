// What a UI error becomes before it is written to puppeteer.log (lib/globalErrors
// → the local `log_ui_error` command), and the limiter that keeps an error loop
// from flooding that file.
//
// A report holds only where the error came from and what it said: no props, no
// component state, no URL query or hash, so file contents, prompts and tokens
// never reach the log. The Rust side clips every field again (4 KB).
import { describeError } from './errorBoundary'

export type UiErrorSource = 'render' | 'vue' | 'router' | 'rejection' | 'window' | 'ignored'

export interface UiErrorReport {
  source: UiErrorSource
  message: string
  stack: string | null
  component: string | null
  info: string | null
  route: string | null
  window: string | null
  boundary: string | null
}

export interface UiErrorContext {
  component?: string | null
  info?: string | null
  route?: string | null
  window?: string | null
  boundary?: string | null
}

const MAX_MESSAGE = 1000
const MAX_STACK_LINES = 10
const MAX_STACK = 2000
const PROD_INFO = 'https://vuejs.org/error-reference/#'

export function buildUiErrorReport(source: UiErrorSource, err: unknown, ctx: UiErrorContext): UiErrorReport {
  return {
    source,
    message: describeError(err).slice(0, MAX_MESSAGE),
    stack: clipStack(err),
    component: ctx.component ?? null,
    info: normalizeInfo(ctx.info),
    route: ctx.route ?? null,
    window: ctx.window ?? null,
    boundary: ctx.boundary ?? null,
  }
}

function clipStack(err: unknown): string | null {
  if (!(err instanceof Error) || !err.stack) return null
  return err.stack.split('\n').slice(0, MAX_STACK_LINES).join('\n').slice(0, MAX_STACK)
}

/** The route as the log names it: its name, else its path (never `fullPath`: query and hash may carry data). */
export function routeLabel(route: { name?: unknown; path?: string } | null | undefined): string | null {
  if (!route) return null
  if (typeof route.name === 'string' && route.name) return route.name
  return route.path ?? null
}

/** Vue's `info`: dev labels as they are, the production error-reference URL as `runtime-<code>`. */
export function normalizeInfo(info: string | null | undefined): string | null {
  if (!info) return null
  return info.startsWith(PROD_INFO) ? info.slice(PROD_INFO.length) : info
}

// Chromium (WebView2) and WebKit report a ResizeObserver callback that resized
// what it observes to `window` as an error. It is a notice, not a fault: the
// observers run again next frame.
const BENIGN_WINDOW_ERRORS = /^ResizeObserver loop (completed with undelivered notifications|limit exceeded)/

/** True for a window `error` message that is not worth an ERROR line. */
export function isBenignWindowError(message: string | null | undefined): boolean {
  return !!message && BENIGN_WINDOW_ERRORS.test(message)
}

/** What makes two reports "the same error" for the limiter. */
export function dedupKey(r: UiErrorReport): string {
  return [r.source, r.message, r.component ?? '', r.info ?? ''].join('\u0000')
}

interface LimiterOptions {
  now?: () => number
  dedupMs?: number
  windowMs?: number
  max?: number
}

const PRUNE_AT = 200

/**
 * `allow(key)`: false for a key seen within `dedupMs`, or once `max` entries
 * were accepted in the last `windowMs`. One per window (webview).
 */
export function createUiErrorLimiter({
  now = Date.now, dedupMs = 10_000, windowMs = 60_000, max = 20,
}: LimiterOptions = {}): (key: string) => boolean {
  const lastSeen = new Map<string, number>()
  const accepted: number[] = []
  return (key) => {
    const t = now()
    const seen = lastSeen.get(key)
    if (seen !== undefined && t - seen < dedupMs) return false
    while (accepted.length && t - accepted[0] >= windowMs) accepted.shift()
    if (accepted.length >= max) return false
    accepted.push(t)
    lastSeen.set(key, t)
    if (lastSeen.size > PRUNE_AT) {
      for (const [k, at] of lastSeen) if (t - at >= dedupMs) lastSeen.delete(k)
    }
    return true
  }
}
