// Pure helpers behind a credential-broker permission prompt (gh, glab, git, aws,
// az, terraform): a short action name for the title, the command's risks and its
// host. Nothing is run; titles go through a passed-in `t`, so no UI text lives here.

import type { PermissionRisk } from './permissionImpact.ts'

export type Translate = (key: string, params?: Record<string, unknown>) => string

export interface BrokerReasonPart {
  code: string
  params?: Record<string, string>
}

/** The `broker` part of a permission event: the CLI's argv after the tool name, the reason as codes. */
export interface BrokerPromptInfo {
  argv?: string[]
  reason?: BrokerReasonPart[]
  allow_for_run?: boolean
}

export interface BrokerRequest {
  tool_name: string
  tool_input?: unknown
  once_only?: boolean
  /** The run's engine; absent for a broker prompt. */
  engine?: string | null
  broker?: BrokerPromptInfo | null
}

export interface BrokerAction {
  /** Key under `permission.impact.action.` */
  key: string
  params: Record<string, string>
}

const WORDS_MAX = 40
const TITLE_MAX = 80
// The agent's purpose reaches the title already capped at 240 by `permissionPurpose`;
// this bound only guards callers that pass a raw purpose. The title wraps, so it is not cut to one line.
const PURPOSE_TITLE_MAX = 240

// Flags of `gh api` / `glab api` that take a value, as the backend's read check knows them.
const API_VALUE_FLAGS = new Set([
  '-X', '--method', '-f', '--raw-field', '-F', '--field', '-H', '--header', '-q', '--jq',
  '-t', '--template', '--hostname', '--cache', '-p', '--preview', '--input',
])
const AWS_GLOBAL_VALUE_FLAGS = new Set([
  '--endpoint-url', '--output', '--query', '--profile', '--region', '--color', '--ca-bundle',
  '--cli-read-timeout', '--cli-connect-timeout', '--cli-binary-format', '--cli-error-format',
])
const AZ_GLOBAL_VALUE_FLAGS = new Set(['--output', '-o', '--query', '--subscription'])
const AZ_GLOBAL_BOOL_FLAGS = new Set(['--debug', '--verbose', '--only-show-errors', '--help', '-h'])
const PR_ACTIONS = new Set(['merge', 'close', 'edit', 'review', 'comment'])
const ISSUE_ACTIONS = new Set(['edit', 'close', 'comment'])
const READ_GROUPS = new Set(['pr', 'mr', 'issue', 'repo', 'project', 'run', 'ci'])
const READ_ACTIONS = new Set(['list', 'view', 'diff', 'status', 'checks'])

function clamp(s: string, max: number): string {
  return s.length > max ? s.slice(0, max - 1).trimEnd() + '…' : s
}

function cap(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1)
}

/** A once-only prompt without an engine: an engine prompt may be once-only too (an MCP sign-in URL). */
export function isBrokerRequest(r: BrokerRequest): boolean {
  return r.once_only === true && !r.engine
}

/** The argv after the tool name: the event's own, else the shown command split on spaces. */
export function brokerArgv(r: BrokerRequest): string[] {
  const own = r.broker?.argv
  if (Array.isArray(own)) return own
  const inp = r.tool_input && typeof r.tool_input === 'object' ? (r.tool_input as Record<string, unknown>) : {}
  const cmd = typeof inp['command'] === 'string' ? inp['command'] : ''
  const words = cmd.split(/\s+/).filter(Boolean)
  return words[0] === r.tool_name ? words.slice(1) : words
}

function words(argv: string[]): string[] {
  return argv.filter((a) => !a.startsWith('-'))
}

interface ApiCall {
  endpoint: string
  method: string | null
  fields: string[]
}

/** Endpoint, explicit method and body fields of an `api` call (argv after `api`). */
function apiCall(rest: string[]): ApiCall {
  const call: ApiCall = { endpoint: '', method: null, fields: [] }
  for (let i = 0; i < rest.length; i++) {
    const tok = rest[i]
    if (!tok.startsWith('-')) {
      if (!call.endpoint) call.endpoint = tok
      continue
    }
    let flag = tok
    let value: string | undefined
    const eq = tok.indexOf('=')
    if (tok.startsWith('--') && eq > 0) {
      flag = tok.slice(0, eq)
      value = tok.slice(eq + 1)
    } else if (!tok.startsWith('--') && tok.length > 2) {
      flag = tok.slice(0, 2)
      value = tok.slice(2)
    }
    // An unknown flag is taken as value-less, as the backend does.
    if (!API_VALUE_FLAGS.has(flag)) continue
    if (value === undefined) value = rest[++i] ?? ''
    if (flag === '-X' || flag === '--method') call.method = value.toUpperCase()
    else if (['-f', '--raw-field', '-F', '--field'].includes(flag)) call.fields.push(value)
  }
  return call
}

function isGraphql(endpoint: string): boolean {
  return endpoint.replace(/^\/+/, '').toLowerCase() === 'graphql'
}

function isMutation(call: ApiCall): boolean {
  return call.fields.some((f) => f.startsWith('query=') && /mutation/i.test(f))
}

/** GET unless `-X` says otherwise or a body field makes it POST. */
function apiMethod(call: ApiCall): string {
  return call.method ?? (call.fields.length ? 'POST' : 'GET')
}

/** `(service, operation)` after skipping aws global flags and their values. */
function awsPath(argv: string[]): string[] {
  const path: string[] = []
  for (let i = 0; i < argv.length && path.length < 2; i++) {
    const a = argv[i]
    if (!a.startsWith('-')) path.push(a.toLowerCase())
    else if (AWS_GLOBAL_VALUE_FLAGS.has(a)) i++
  }
  return path
}

/**
 * The az command words, up to the first command-specific flag. `interleaved`
 * means a word came after a global flag (`az -o json account show`).
 */
function azPath(argv: string[]): { path: string[]; interleaved: boolean } {
  const path: string[] = []
  let seenGlobal = false
  let interleaved = false
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]
    if (!a.startsWith('-')) {
      if (seenGlobal) interleaved = true
      path.push(a.toLowerCase())
      continue
    }
    const name = a.split('=')[0]
    if (AZ_GLOBAL_VALUE_FLAGS.has(name)) {
      seenGlobal = true
      if (!a.includes('=')) i++
    } else if (AZ_GLOBAL_BOOL_FLAGS.has(name)) seenGlobal = true
    else break
  }
  return { path, interleaved }
}

function flagValue(argv: string[], names: string[]): string | null {
  for (let i = 0; i < argv.length; i++) {
    const [name, attached] = argv[i].split(/=(.*)/s)
    if (names.includes(name)) return attached ?? argv[i + 1] ?? null
  }
  return null
}

function generic(tool: string, argv: string[]): BrokerAction {
  return { key: 'generic', params: { tool, words: clamp(words(argv).slice(0, 2).join(' '), WORDS_MAX) } }
}

function ghAction(tool: 'gh' | 'glab', argv: string[]): BrokerAction {
  const provider = tool === 'gh' ? 'GitHub' : 'GitLab'
  const w = words(argv)
  const [group, action = '', next = ''] = w
  if (group === 'api') {
    const call = apiCall(argv.slice(argv.indexOf('api') + 1))
    if (isGraphql(call.endpoint)) {
      return { key: isMutation(call) ? 'graphqlWrite' : 'graphqlRead', params: { provider, tool } }
    }
    if (call.endpoint) {
      const method = apiMethod(call)
      const key = method === 'DELETE' ? 'apiDelete' : method === 'GET' || method === 'HEAD' ? 'apiRead' : 'apiWrite'
      return { key, params: { provider } }
    }
  }
  const n = /^\d+$/.test(next) ? next : ''
  if (group === (tool === 'gh' ? 'pr' : 'mr')) {
    const kind = tool === 'gh' ? 'PR' : 'MR'
    if (action === 'create') return { key: 'prCreate', params: { kind } }
    if (PR_ACTIONS.has(action)) return { key: `pr${cap(action)}${n ? 'N' : ''}`, params: n ? { kind, n } : { kind } }
  }
  if (group === 'issue') {
    if (action === 'create') return { key: 'issueCreate', params: {} }
    if (ISSUE_ACTIONS.has(action)) return { key: `issue${cap(action)}${n ? 'N' : ''}`, params: n ? { n } : {} }
  }
  return generic(tool, argv)
}

/** The action a broker command performs, as a key and its parameters. */
export function brokerAction(r: BrokerRequest): BrokerAction {
  const tool = r.tool_name
  const argv = brokerArgv(r)
  if (tool === 'gh' || tool === 'glab') return ghAction(tool, argv)
  const first = words(argv)[0] ?? ''
  if (tool === 'git' && first === 'push') return { key: 'gitPush', params: {} }
  if (tool === 'terraform' && first === 'apply') return { key: 'terraformApply', params: {} }
  if (tool === 'terraform' && first === 'destroy') return { key: 'terraformDestroy', params: {} }
  if (tool === 'az' && azPath(argv).path[0] === 'rest') return { key: 'azRest', params: {} }
  if (tool === 'aws') {
    const [service, operation] = awsPath(argv)
    if (service && operation) return { key: 'aws', params: { service, operation } }
  }
  return generic(tool, argv)
}

const READ: PermissionRisk[] = ['read', 'network']
const WRITE: PermissionRisk[] = ['write', 'network']
const DELETE: PermissionRisk[] = ['delete', 'network']

function cloudRisks(tool: string, argv: string[]): PermissionRisk[] | null {
  if (tool === 'aws') {
    const [service = '', op = ''] = awsPath(argv)
    if (/^(get|list|describe)-/.test(op)) return READ
    if (/^(delete|remove|terminate)-/.test(op) || (service === 's3' && (op === 'rm' || op === 'rb'))) return DELETE
  }
  if (tool === 'az') {
    const { path, interleaved } = azPath(argv)
    // A global flag before or between the words can hide the real verb
    // (`az vm delete -o json list`), so the last word cannot be trusted.
    if (interleaved) return WRITE
    const last = path[path.length - 1] ?? ''
    if (path[0] === 'rest') return (flagValue(argv, ['--method', '-m']) ?? '').toUpperCase() === 'GET' ? READ : WRITE
    if (last === 'list' || last === 'show') return READ
    if (last === 'delete') return DELETE
  }
  return null
}

/** Risk labels of a broker command; every one goes over the network. */
export function brokerRisks(r: BrokerRequest): PermissionRisk[] {
  const tool = r.tool_name
  const argv = brokerArgv(r)
  const { key } = brokerAction(r)
  if (key === 'graphqlRead' || key === 'apiRead') return READ
  if (key === 'apiDelete' || key === 'terraformDestroy') return DELETE
  if (key === 'gitPush') {
    return argv.some((a) => a === '-f' || a.startsWith('--force')) ? ['write', 'delete', 'network'] : WRITE
  }
  if (tool === 'gh' || tool === 'glab') {
    const [group = '', action = ''] = words(argv)
    if (READ_GROUPS.has(group) && READ_ACTIONS.has(action)) return READ
    if (action === 'delete') return DELETE
  }
  return cloudRisks(tool, argv) ?? WRITE
}

/** The API host a gh / glab command talks to; null when the command does not say. */
export function brokerHost(r: BrokerRequest): string | null {
  if (r.tool_name !== 'gh' && r.tool_name !== 'glab') return null
  const host = flagValue(brokerArgv(r), ['--hostname'])
  if (host) return host
  return r.tool_name === 'gh' ? 'api.github.com' : null
}

/** The prompt's title: the translated action name, cut to one short line. */
export function brokerTitle(r: BrokerRequest, t: Translate): string {
  const { key, params } = brokerAction(r)
  return clamp(t(`permission.impact.action.${key}`, params), TITLE_MAX)
}

/**
 * Why the broker asks, in the app's language: each reason part translated and
 * joined. Null when there are no parts or one has a code this build does not
 * know, so the caller shows the backend's English text instead of half a sentence.
 * Codes in `skip` are left out; '' (not null) when nothing is left to say.
 */
export function brokerReasonText(
  r: BrokerRequest,
  t: Translate,
  has: (key: string) => boolean,
  skip: readonly string[] = [],
): string | null {
  const parts = r.broker?.reason ?? []
  if (!parts.length) return null
  if (!parts.every((p) => has(`permission.brokerReason.${p.code}`))) return null
  return parts
    .filter((p) => !skip.includes(p.code))
    .map((p) => t(`permission.brokerReason.${p.code}`, p.params ?? {}))
    .join(' · ')
}

// ── Header of a broker prompt (UX-129) ─────────────────────────────────────

/** Actions whose name already says what the command is for, so they can be the title. */
const PURPOSE_KEYS = new Set([
  'prCreate', 'prMerge', 'prMergeN', 'prClose', 'prCloseN', 'prEdit', 'prEditN',
  'prReview', 'prReviewN', 'prComment', 'prCommentN',
  'issueCreate', 'issueEdit', 'issueEditN', 'issueClose', 'issueCloseN', 'issueComment', 'issueCommentN',
  'gitPush', 'terraformApply', 'terraformDestroy',
])

// `gh api` REST calls whose method and path say what they are for: [method, path, key].
const API_PURPOSES: [string, RegExp, string][] = [
  ['POST', /^repos\/[^/]+\/[^/]+\/issues\/(\d+)\/comments$/, 'apiCommentN'],
  ['POST', /^repos\/[^/]+\/[^/]+\/pulls\/(\d+)\/reviews$/, 'prReviewN'],
  ['POST', /^repos\/[^/]+\/[^/]+\/issues$/, 'issueCreate'],
  ['POST', /^repos\/[^/]+\/[^/]+\/pulls$/, 'prCreate'],
  ['POST', /^(?:orgs|users)\/[^/]+\/projectsV2\/\d+\/items$/, 'projectItemAdd'],
  ['PATCH', /^(?:orgs|users)\/[^/]+\/projectsV2\/\d+\/items\/\d+$/, 'projectItemEdit'],
  ['DELETE', /^(?:orgs|users)\/[^/]+\/projectsV2\/\d+\/items\/\d+$/, 'projectItemDelete'],
]

function apiPurpose(argv: string[]): BrokerAction | null {
  const call = apiCall(argv.slice(argv.indexOf('api') + 1))
  if (!call.endpoint || isGraphql(call.endpoint)) return null
  const path = call.endpoint.replace(/^\/+/, '').split('?')[0]
  const method = apiMethod(call)
  for (const [m, re, key] of API_PURPOSES) {
    const hit = method === m ? re.exec(path) : null
    if (hit) return { key, params: hit[1] ? { kind: 'PR', n: hit[1] } : { kind: 'PR' } }
  }
  return null
}

/** What a broker command is for, when Puppeteer can tell from the command alone; null otherwise. */
export function brokerPurpose(r: BrokerRequest): BrokerAction | null {
  const named = brokerAction(r)
  if (PURPOSE_KEYS.has(named.key)) return named
  const argv = brokerArgv(r)
  return r.tool_name === 'gh' && words(argv)[0] === 'api' ? apiPurpose(argv) : null
}

export interface BrokerHeadline {
  text: string
  /** `label`: Puppeteer named it from the command; `purpose`: the agent's own words; `action`: what the call does. */
  source: 'label' | 'purpose' | 'action'
}

/**
 * The broker prompt's title. Puppeteer's own name comes first because the agent's
 * words are not checked against the command; then the agent's purpose (first
 * line); then the bare action ("Write via GitHub API").
 */
export function brokerHeadline(r: BrokerRequest, purpose: string | null | undefined, t: Translate): BrokerHeadline {
  const label = brokerPurpose(r)
  if (label) return { text: clamp(t(`permission.impact.action.${label.key}`, label.params), TITLE_MAX), source: 'label' }
  const first = (purpose ?? '').trim().split('\n')[0].trim()
  if (first) return { text: clamp(first, PURPOSE_TITLE_MAX), source: 'purpose' }
  return { text: brokerTitle(r, t), source: 'action' }
}

const COMMAND_WORD = /^[a-z][a-z0-9-]*$/i

/** The command as a person names it: `gh api`, `gh pr merge`, `git push`, `aws s3`. */
export function brokerToolLabel(r: BrokerRequest): string {
  const tool = r.tool_name
  const argv = brokerArgv(r)
  const path = tool === 'aws' ? awsPath(argv) : tool === 'az' ? azPath(argv).path : words(argv)
  const two = tool === 'aws' || tool === 'az' || ((tool === 'gh' || tool === 'glab') && path[0] !== 'api')
  const shown: string[] = []
  for (const w of path.slice(0, two ? 2 : 1)) {
    if (!COMMAND_WORD.test(w)) break
    shown.push(w)
  }
  return [tool, ...shown].join(' ')
}

/** The accounts a broker command runs as (`GitHub @me`), from its reason; `title` keeps the full text. */
export function brokerAccounts(r: BrokerRequest): { text: string; title: string }[] {
  return (r.broker?.reason ?? [])
    .filter((p) => p.code === 'asAccount')
    .map((p) => {
      const provider = p.params?.provider ?? ''
      const account = p.params?.account ?? ''
      const login = /\(@([^)\s]+)\)/.exec(account)?.[1]
      const short = login ? `@${login}` : account.replace(/^"(.*)"$/, '$1')
      return { text: `${provider} ${short}`.trim(), title: `${provider} ${account}`.trim() }
    })
}
