// What a stopped or failed turn is called, for Claude and Codex alike. The CLI, the SDK and
// the Codex sidecar each word a broken turn in raw English (`[ede_diagnostic] …`, stack
// traces, hint prefixes); this file is the one place that turns them into a kind, an i18n
// title and a next step. Kept free of Vue / DOM / `@/` imports so it can be unit-tested
// with `node --test`.

import type { TurnCutReason } from './turnCut.ts'

export type TurnFailureKind =
  | 'interrupted' | 'usage_limit' | 'network' | 'resume_point_missing'
  | 'process_crashed' | 'process_exited'
  | 'context_window' | 'not_signed_in' | 'overloaded' // Codex codexErrorInfo
  | 'unknown'

export interface TurnFailureInput {
  /** entry.text of the result, or of an `error` entry. */
  text: string
  /** The turn has a `turn_cut` mark: its reason ('' = unknown); undefined/null = no mark. */
  cut?: TurnCutReason | null
  /** Codex `codex_error_info` reduced to its code (result entry `error_code`). */
  errorCode?: string | null
}

export interface TurnFailureView {
  tone: 'stopped' | 'error'
  kind: TurnFailureKind
  /** i18n key under `streamLog.failure.*`, e.g. 'streamLog.failure.network'. */
  titleKey: string
  /** Optional i18n key of a one-line "what to do next". */
  hintKey?: string
  /** Raw text kept for "Technical details"; '' only when the text is empty. */
  detail: string
}

// Codex `codexErrorInfo` codes (the keys of CODEX_ERROR_HINTS in sidecar-codex/main.mjs).
// Classified by code, never by the English hint the sidecar puts in front of the reason.
const CODEX_CODES: Readonly<Record<string, TurnFailureKind>> = {
  usageLimitExceeded: 'usage_limit',
  contextWindowExceeded: 'context_window',
  unauthorized: 'not_signed_in',
  serverOverloaded: 'overloaded',
}

// Matched against the first line of the message (SDK wrapper and one `Error: ` removed).
// Prefixes and stable words only: codes, uuids, numbers and reset times vary per turn.
const TEXT_PATTERNS: ReadonlyArray<readonly [RegExp, TurnFailureKind]> = [
  [/^\[ede_diagnostic\]/, 'interrupted'], // CLI: error_during_execution summary, written after a user interrupt
  [/^prompt_check:/, 'interrupted'], // Puppeteer: the turn was stopped before its prompt was checked
  [/^API Error: Can't reach the API server\b/, 'network'], // CLI: "… check your internet or DNS (ENOTFOUND)"
  [/^You've hit your\b.*\blimit\b/, 'usage_limit'], // CLI: 5-hour / monthly / … limit "· resets <time>"
  [/^No message found with message\.uuid of\b/, 'resume_point_missing'], // CLI: resume at a message that no longer exists
  [/^Claude Code process terminated by signal\b/, 'process_crashed'], // SDK: the CLI was killed (SIGKILL, SIGTERM…)
  [/^Claude Code process exited with code\b/, 'process_exited'], // SDK: the CLI exited non-zero
  // Not anchored: the CLI names the reason first ("Invalid API key", …) and the stable part last.
  [/\bPlease run \/login\b/, 'not_signed_in'], // CLI: "Invalid API key · Please run /login" (claude_accounts/signed_out_tests.rs)
  [/^Codex is not signed in\b/, 'not_signed_in'], // Puppeteer: the Codex sidecar's sign-in check (sidecar-codex/account-check.mjs)
]

const HINTS: Readonly<Partial<Record<TurnFailureKind, string>>> = {
  usage_limit: 'streamLog.failure.hint.usage_limit',
  network: 'streamLog.failure.hint.network',
  resume_point_missing: 'streamLog.failure.hint.resume_point_missing',
  context_window: 'streamLog.failure.hint.context_window',
  not_signed_in: 'streamLog.failure.hint.not_signed_in',
  process_crashed: 'streamLog.failure.hint.retry',
  process_exited: 'streamLog.failure.hint.retry',
  overloaded: 'streamLog.failure.hint.retry',
  unknown: 'streamLog.failure.hint.retry',
}

// Older run logs hold err.stack ("Error: …" + frames); the sidecar now sends err.message (no "Error: ", no frames).
const SDK_ERROR_RESULT = /^(?:Error: )?Claude Code returned an error result: ([\s\S]*)$/
const STACK_FRAME = /^\s+at\s/

/**
 * The SDK wrapper text without its prefix: "[Error: ]Claude Code returned an error result: X" → "X"
 * (every line of X, stack frames dropped), else null.
 */
export function sdkErrorResultText(text: string): string | null {
  const m = SDK_ERROR_RESULT.exec(splitStack(text).head)
  return m ? m[1] : null
}

/** First line(s) vs the `    at …` stack frames of an error text. */
export function splitStack(text: string): { head: string; stack: string } {
  const lines = text.split('\n')
  const i = lines.findIndex((line) => STACK_FRAME.test(line))
  if (i < 0) return { head: text, stack: '' }
  return { head: lines.slice(0, i).join('\n').trimEnd(), stack: lines.slice(i).join('\n') }
}

function classifyText(text: string): TurnFailureKind {
  const core = sdkErrorResultText(text) ?? text
  // stderr lines carry err.stack, so the SDK's own message arrives as "Error: Claude Code process …".
  const line = splitStack(core).head.split('\n', 1)[0].trim().replace(/^Error:\s*/, '')
  return TEXT_PATTERNS.find(([pattern]) => pattern.test(line))?.[1] ?? 'unknown'
}

export function describeTurnFailure(input: TurnFailureInput): TurnFailureView {
  const { text, cut, errorCode } = input
  // '' is a real cut reason (an older log), so test for presence, not truthiness.
  const kind: TurnFailureKind =
    cut !== undefined && cut !== null
      ? 'interrupted'
      : errorCode && Object.prototype.hasOwnProperty.call(CODEX_CODES, errorCode)
        ? CODEX_CODES[errorCode]
        : classifyText(text)
  const view: TurnFailureView = {
    tone: kind === 'interrupted' ? 'stopped' : 'error',
    kind,
    titleKey: `streamLog.failure.${kind}`,
    detail: text,
  }
  const hintKey = HINTS[kind]
  if (hintKey) view.hintKey = hintKey
  return view
}
