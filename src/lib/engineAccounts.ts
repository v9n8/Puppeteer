// Settings → Engines & accounts (UX-42): the one list of Claude and Codex
// accounts, and the steps of a sign-in. Pure, so it is unit-tested
// (__tests__/engineAccounts.test.mjs); the components only add the labels.

export type AccountKind = 'claude' | 'codex'

export function accountKey(kind: AccountKind, id: string): string {
  return `${kind}:${id}`
}

/** Row key of the shared `~/.codex` login. */
export const SHARED_CODEX_KEY = 'codex:shared'

export function showSharedCodexLogin(
  accounts: readonly { is_default: boolean }[],
  authFilePresent: boolean | null,
): boolean {
  return authFilePresent === true || !accounts.some((account) => account.is_default)
}

interface AccountLike {
  id: string
  label: string
  email: string | null
  auth_method: string | null
  status: string
  is_default: boolean
}

/** A budget verdict; only a `plan` one carries a real percentage. */
interface PlanVerdict {
  source: string
  percent: number
  period: string
  is_warning: boolean
  is_over: boolean
}

export interface AccountUsage {
  percent: number
  period: string
  warning: boolean
  over: boolean
}

export interface AccountRow {
  key: string
  kind: AccountKind
  /** null: the shared ~/.codex login, which is not an account of Puppeteer's. */
  id: string | null
  label: string
  status: string | null
  /** E-mail, else the sign-in method. */
  detail: string | null
  isDefault: boolean
  usage: AccountUsage | null
}

function usageOf(v: PlanVerdict | null | undefined): AccountUsage | null {
  return v?.source === 'plan'
    ? { percent: v.percent, period: v.period, warning: v.is_warning, over: v.is_over }
    : null
}

function row(kind: AccountKind, a: AccountLike, usage: AccountUsage | null): AccountRow {
  return {
    key: accountKey(kind, a.id),
    kind,
    id: a.id,
    label: a.label,
    status: a.status,
    detail: a.email ?? a.auth_method,
    isDefault: a.is_default,
    usage,
  }
}

/**
 * Claude accounts, then Codex. The CLI login has a row when its auth file
 * exists or when the app uses it as the default. Every login has its own usage.
 */
export function accountRows(input: {
  claude: AccountLike[]
  claudeBudgets: Record<string, PlanVerdict | undefined>
  codex: AccountLike[]
  codexBudgets: Record<string, PlanVerdict | undefined>
  sharedCodexAuthFile: boolean | null
  sharedCodexLabel: string
  sharedCodexUsage: PlanVerdict | null
}): AccountRow[] {
  const rows = input.claude.map((a) => row('claude', a, usageOf(input.claudeBudgets[a.id])))
  if (showSharedCodexLogin(input.codex, input.sharedCodexAuthFile)) {
    rows.push({
      key: SHARED_CODEX_KEY,
      kind: 'codex',
      id: null,
      label: input.sharedCodexLabel,
      status: input.sharedCodexAuthFile === null
        ? null
        : input.sharedCodexAuthFile ? 'auth_file_found' : 'auth_file_missing',
      detail: null,
      isDefault: !input.codex.some((a) => a.is_default),
      usage: usageOf(input.sharedCodexUsage),
    })
  }
  rows.push(...input.codex.map((a) => row('codex', a, usageOf(input.codexBudgets[a.id]))))
  return rows
}

export type LoginStepState = 'done' | 'active' | 'pending'

/**
 * The steps of a running sign-in. `open`: the sign-in page, done once the CLI
 * printed its link. `code` (Codex device flow only): the one-time code to type
 * on that page. `wait`: the CLI waiting for the sign-in, which in the device
 * flow can't start before the code is there.
 */
export function loginSteps(run: { url: string | null; code: string | null; deviceAuth: boolean }) {
  const steps: { key: 'open' | 'code' | 'wait'; state: LoginStepState }[] = [
    { key: 'open', state: run.url ? 'done' : 'active' },
  ]
  if (run.deviceAuth) steps.push({ key: 'code', state: run.code ? 'done' : 'active' })
  steps.push({ key: 'wait', state: run.deviceAuth && !run.code ? 'pending' : 'active' })
  return steps
}

/**
 * Device-code sign-in: the page link and the one-time code, each shown as text
 * with a copy button so they can be typed on another machine. null outside the
 * device flow.
 */
export function deviceLoginDetails(run: { url: string | null; code: string | null; deviceAuth: boolean }) {
  return run.deviceAuth ? { url: run.url, code: run.code } : null
}

/**
 * Whether to offer "Sign in from another machine". Codex: until the device-code
 * flow runs (it restarts the CLI with `--device-auth`). Claude: once the CLI
 * printed its manual URL and until the user picked that path; the same CLI
 * keeps waiting, so nothing restarts.
 */
export function offersAnotherMachine(
  kind: AccountKind,
  run: { url: string | null; deviceAuth: boolean },
  manual: boolean,
): boolean {
  return kind === 'codex' ? !run.deviceAuth : !!run.url && !manual
}

/**
 * Claude from another machine: the manual URL to open there (shown as text with
 * a copy button, beside the paste field for the code that page shows). null
 * until the user picked that path and the URL is known.
 */
export function claudeManualLogin(run: { url: string | null }, manual: boolean): { url: string } | null {
  return manual && run.url ? { url: run.url } : null
}

/**
 * Whether a failed `codex login --device-auth` looks like OpenAI refusing
 * device-code sign-in (the per-account toggle in ChatGPT security settings is
 * off). The real wording is unverified, so match loosely: a mention of device
 * code/auth together with a "not enabled / not allowed" kind of word. That
 * refusal comes when the code is requested, so once a code was issued a
 * failure is something else (the CLI's prompt alone already mentions the
 * device code).
 */
export function isCodexDeviceAuthRefusal(error: string, codeIssued: boolean): boolean {
  if (codeIssued) return false
  const s = error.toLowerCase().replace(/[-_]+/g, ' ')
  const mentionsDevice = /device ?(code|auth)/.test(s)
  const refusal =
    /(not enabled|disabled|not allowed|not permitted|enable|turn on|security settings|forbidden|unauthori[sz]ed|\b40[13]\b|permission)/.test(s)
  return mentionsDevice && refusal
}

/**
 * What a sign-in shows under its steps while it runs. `note`: the CLI's own
 * latest message (e.g. it could not read a pasted code), muted, because the
 * CLI keeps waiting after it. `error`: a real failure, such as the code not
 * reaching the CLI, in red. Once the run ended both are null: the result
 * banner says how it ended.
 */
export function loginMessages(run: { state: string; note: string | null; error: string | null }): {
  note: string | null
  error: string | null
} {
  return run.state === 'running' ? { note: run.note, error: run.error } : { note: null, error: null }
}
