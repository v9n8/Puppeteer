// The commit dialog (TU-05): payloads of the `git_ship_*` commands and the
// pure rules the dialog follows — which actions a remote offers, which
// accounts it can push with, when the default-branch warning shows, and the
// draft guard (an AI draft never overwrites what the user typed). Pure (no
// Vue, no `@/` imports) so `node --test` loads it.

import type { GitChangedFile } from './gitPatch'

export type ShipAction = 'commit' | 'push' | 'pr'
export type ShipProvider = 'github' | 'gitlab' | 'other'
export type ShipTransport = 'https' | 'ssh' | 'other'

export interface ShipRemote {
  name: string
  /** Without user or password. */
  url: string
  host: string
  provider: ShipProvider
  transport: ShipTransport
  pr_supported: boolean
}

export interface ShipAccount {
  id: string
  label: string
  provider: 'github' | 'gitlab'
  host: string
  is_default: boolean
  has_token: boolean
}

export interface ShipInfo {
  top: string
  branch: string | null
  default_branch: string | null
  is_default_branch: boolean
  upstream: string | null
  files: GitChangedFile[]
  remotes: ShipRemote[]
  selected_remote: string | null
  accounts: ShipAccount[]
}

export interface TraceHit {
  field: string
  line: number
  text: string
}

export type CommitResult =
  | { kind: 'committed'; sha: string; short: string }
  | { kind: 'hook_failed'; output: string }
  | { kind: 'ai_trace'; hits: TraceHit[] }

export type PushResult = { kind: 'pushed'; remote: string; branch: string } | { kind: 'failed'; output: string }

export interface PrDraft {
  title: string
  body: string
  base: string
  template_used: boolean
}

export type PrResult =
  | { kind: 'created'; url: string; number: number }
  | { kind: 'ai_trace'; hits: TraceHit[] }
  | { kind: 'failed'; message: string }

/** The actions a remote offers: a PR only on GitHub, a push only over HTTPS or SSH. */
export function actionsFor(remote: ShipRemote | null): ShipAction[] {
  if (!remote || remote.transport === 'other') return ['commit']
  return remote.pr_supported ? ['commit', 'push', 'pr'] : ['commit', 'push']
}

/** Commit needs at least one checked file and a message. */
export function canCommit(checked: ReadonlySet<string> | readonly string[], message: string): boolean {
  const n = 'size' in checked ? checked.size : checked.length
  return n > 0 && message.trim() !== ''
}

/** A push from the default branch asks first (create a branch, or push anyway). */
export function needsBranchWarning(info: Pick<ShipInfo, 'is_default_branch'>, action: ShipAction): boolean {
  return action !== 'commit' && info.is_default_branch
}

/**
 * The project's accounts that act on `remote`: same provider and, for GitLab, same host. An HTTPS
 * push needs one; over SSH the push uses the user's key, but a GitHub PR still needs a GitHub account.
 */
export function accountsFor(accounts: readonly ShipAccount[], remote: ShipRemote | null): ShipAccount[] {
  if (!remote || (remote.transport !== 'https' && !remote.pr_supported)) return []
  return accounts.filter((a) => a.provider === remote.provider && (a.provider === 'github' || a.host === remote.host))
}

/** A PR needs a chosen GitHub account with a token: never sent with an empty or unknown id. */
export function canCreatePr(accounts: readonly ShipAccount[], remote: ShipRemote | null, accountId: string): boolean {
  return !!remote?.pr_supported && accountsFor(accounts, remote).some((a) => a.id === accountId && a.has_token)
}

/** The account the dialog starts on: the project's default for that provider, else one with a token. */
export function defaultAccount(accounts: readonly ShipAccount[], remote: ShipRemote | null): string | null {
  const list = accountsFor(accounts, remote)
  return (list.find((a) => a.is_default) ?? list.find((a) => a.has_token) ?? list[0])?.id ?? null
}

/** The Changed files tab offers "Commit…" on its uncommitted source of a git repository. */
export function showCommitEntry(source: string, info: unknown): boolean {
  return source === 'uncommitted' && !!info
}

/** A branch name git accepts (`git check-ref-format --branch`); the backend checks again. */
export function validBranchName(name: string): boolean {
  if (!name || name === '@' || /^[-/]|[/.]$|\.\.|@\{|\/\/|[\s~^:?*[\\]/.test(name)) return false
  if (/[\u0000-\u001f\u007f]/.test(name)) return false
  return name.split('/').every((p) => !p.startsWith('.') && !p.endsWith('.lock'))
}

/**
 * The message field and its draft requests. `req` names the latest request;
 * `dirty`: the user typed since it started, so its answer is dropped.
 */
export interface DraftField {
  text: string
  req: number
  dirty: boolean
}

export function newDraftField(): DraftField {
  return { text: '', req: 0, dirty: false }
}

/** A new draft request ("Rewrite", or on open): a later answer may fill the field. */
export function startDraft(f: DraftField): { field: DraftField; req: number } {
  const req = f.req + 1
  return { field: { ...f, req, dirty: false }, req }
}

/** The user typed. */
export function editDraft(f: DraftField, text: string): DraftField {
  return { ...f, text, dirty: true }
}

/** A draft answer: written only for the latest request and when nobody typed since. */
export function applyDraft(f: DraftField, req: number, text: string): DraftField {
  if (req !== f.req || f.dirty) return f
  return { ...f, text }
}
