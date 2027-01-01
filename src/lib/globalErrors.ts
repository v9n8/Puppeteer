// App-wide UI error logging for a desktop window (main.ts).
//
// Without it an error thrown in a component outside an ErrorBoundary, a
// promise nobody awaited or a failed lazy route vanishes in a release build
// (no devtools there). Each one is written to puppeteer.log through the local
// `log_ui_error` command, clipped and rate-limited (lib/uiErrorLog), and
// mirrored to the webview console. Nothing is shown to the user here: panes
// have ErrorBoundary for that. Never throws, never reloads.
import { invoke } from '@/lib/tauri'
import type { App, ComponentPublicInstance } from 'vue'
import { isNavigationFailure, type Router } from 'vue-router'
import {
  buildUiErrorReport, createUiErrorLimiter, dedupKey, isBenignWindowError, routeLabel, type UiErrorSource,
} from './uiErrorLog'

interface ReportExtra {
  instance?: ComponentPublicInstance | null
  info?: string | null
  boundary?: string | null
}

let windowLabel: string | null = null
let currentRoute: () => string | null = () => null
let allow = createUiErrorLimiter()
// Filled by router.onError below: those errors are already in puppeteer.log.
const routerErrors = new WeakSet<object>()
const reportedByRouter = (err: unknown) => typeof err === 'object' && err !== null && routerErrors.has(err)

function componentName(instance: ComponentPublicInstance | null | undefined): string | null {
  if (!instance) return null
  const options = instance.$options as { name?: string; __name?: string }
  return options.name ?? options.__name ?? 'anonymous'
}

/** Log one UI error (console + puppeteer.log). Safe to call from any error path. */
export function reportUiError(source: UiErrorSource, err: unknown, extra: ReportExtra = {}): void {
  try {
    const report = buildUiErrorReport(source, err, {
      component: componentName(extra.instance),
      info: extra.info,
      route: currentRoute(),
      window: windowLabel,
      boundary: extra.boundary,
    })
    console.error(`[${windowLabel ?? '?'}] ${source} error in <${report.component ?? '-'}>`, err)
    if (!allow(dedupKey(report))) return
    // A failed write must not become a new unhandled rejection (that would loop).
    invoke('log_ui_error', { report }).catch((e) => console.warn('log_ui_error failed', e))
  } catch (e) {
    console.warn('reportUiError failed', e)
  }
}

/** Log an error the caller handles on purpose (it shows its own toast or none) so it still reaches puppeteer.log. */
export function logIgnored(context: string, err: unknown): void {
  reportUiError('ignored', err, { info: context })
}

/**
 * Catch handler for a push / replace whose caller shows nothing on failure: a
 * navigation failure is expected, a router error is already logged by onError,
 * anything else (an afterEach hook, the history write) still reaches puppeteer.log.
 */
export function logNavError(context: string, err: unknown): void {
  if (isNavigationFailure(err) || reportedByRouter(err)) return
  logIgnored(context, err)
}

/**
 * Install the app's error handler and the window listeners. `target` is the
 * window; a parameter so tests can hand in their own event target.
 */
export function installGlobalErrorLogging(
  app: App, router: Router, label: string, target: EventTarget = window,
): void {
  windowLabel = label
  currentRoute = () => routeLabel(router.currentRoute.value)
  allow = createUiErrorLimiter()
  app.config.errorHandler = (err, instance, info) => reportUiError('vue', err, { instance, info })
  // A failed navigation also rejects the push / replace promise, and most callers
  // do not catch it: that same error then arrives as an unhandled rejection.
  router.onError((err) => {
    if (typeof err === 'object' && err !== null) routerErrors.add(err)
    reportUiError('router', err)
  })
  target.addEventListener('unhandledrejection', (e) => {
    const reason = (e as PromiseRejectionEvent).reason
    if (reportedByRouter(reason)) return
    reportUiError('rejection', reason)
  })
  target.addEventListener('error', (e) => {
    const event = e as ErrorEvent
    if (!event.error && isBenignWindowError(event.message)) return
    reportUiError('window', event.error ?? event.message)
  })
}
