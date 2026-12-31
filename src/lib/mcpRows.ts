// Pure helpers behind the MCP servers screen: the recommended catalog, the
// sidebar rows (user servers, the built-in native servers, catalog entries;
// found-on-this-machine rows come from mcpSuggestions.ts),
// their filtering + grouping, and the editor form's parsing / validation /
// dirty snapshot. Secret VALUEs only ever pass through in memory here — never
// into a row, a URL or a log.
import { haystack, matchesSearch, type RowGroup } from './listGroups.ts'

export type McpTransport = 'stdio' | 'http' | 'sse'
/** A stored server's transport: a form transport, or `claudeai` for a managed claude.ai
 *  connector (no command / url; its description is the claude.ai name). */
export type McpServerTransport = McpTransport | 'claudeai'

/** The subset of the store's McpServer these helpers read. */
export interface McpServerLike {
  id: string
  name: string
  description: string
  transport: McpServerTransport
  command: string | null
  args: string[]
  url: string | null
  enabled: boolean
  /** Proposed by an agent, not reviewed yet. */
  proposed?: boolean
}

/**
 * One-click catalog of commonly useful third-party MCP servers. Adding one
 * creates a stub (empty secret values) the user finishes in the detail pane.
 */
export interface CatalogEntry {
  name: string
  description: string
  transport: McpTransport
  command?: string
  args?: string[]
  url?: string
  env?: string[]
  /** Non-secret values prefilled on add, e.g. a read-only switch; secrets stay blank. */
  envDefaults?: Record<string, string>
}

// Listed in this order: day-to-day work channels (chat, browser) first, then
// docs/issue trackers and design, then coding aids.
export const MCP_CATALOG: CatalogEntry[] = [
  // Read-only by default: a session drafts replies, the user sends them, so a
  // prompt-injected message can't post in the user's name.
  { name: 'telegram', description: 'Read Telegram as your user account, read-only by default (api_id/api_hash from my.telegram.org; sign in once via the login tool).', transport: 'stdio', command: 'npx', args: ['-y', 'mcp-telegram@latest'], env: ['TELEGRAM_API_ID', 'TELEGRAM_API_HASH', 'MCP_TELEGRAM_READONLY'], envDefaults: { MCP_TELEGRAM_READONLY: '1' } },
  { name: 'slack', description: 'Read Slack channels & threads (user token, xoxp-).', transport: 'stdio', command: 'npx', args: ['-y', 'slack-mcp-server@latest', '--transport', 'stdio'], env: ['SLACK_MCP_XOXP_TOKEN'] },
  { name: 'discord', description: 'Read Discord channels & threads with a bot token (grant it only View Channels + Read Message History).', transport: 'stdio', command: 'npx', args: ['-y', 'mcp-discord@latest'], env: ['DISCORD_TOKEN'] },
  { name: 'chrome-devtools', description: 'Inspect console, network & performance in a live Chrome.', transport: 'stdio', command: 'npx', args: ['-y', 'chrome-devtools-mcp@latest'] },
  { name: 'playwright', description: 'Drive a real browser for testing & scraping.', transport: 'stdio', command: 'npx', args: ['-y', '@playwright/mcp@latest'] },
  { name: 'notion', description: 'Search & edit Notion pages and databases (integration secret).', transport: 'stdio', command: 'npx', args: ['-y', '@notionhq/notion-mcp-server'], env: ['NOTION_TOKEN'] },
  { name: 'atlassian', description: 'Jira issues & Confluence pages. Requires uv (uvx).', transport: 'stdio', command: 'uvx', args: ['mcp-atlassian'], env: ['JIRA_URL', 'JIRA_USERNAME', 'JIRA_API_TOKEN', 'CONFLUENCE_URL', 'CONFLUENCE_USERNAME', 'CONFLUENCE_API_TOKEN'] },
  { name: 'figma', description: 'Design context from Figma Desktop (enable the MCP server in Dev Mode).', transport: 'http', url: 'http://127.0.0.1:3845/mcp' },
  { name: 'context7', description: 'Up-to-date library docs to reduce hallucinated APIs.', transport: 'http', url: 'https://mcp.context7.com/mcp' },
  { name: 'sequential-thinking', description: 'Structured step-by-step reasoning scratchpad.', transport: 'stdio', command: 'npx', args: ['-y', '@modelcontextprotocol/server-sequential-thinking'] },
]

/** The env rows a catalog add creates: its defaults filled in, everything else blank. */
export function catalogEnv(item: CatalogEntry): { key: string; value: string }[] {
  return (item.env ?? []).map((key) => ({ key, value: item.envDefaults?.[key] ?? '' }))
}

/**
 * A catalog entry's env keys as the detail pane shows them: secrets the user
 * types, and preset `KEY=value` pairs kept apart so a read-only switch is not
 * mistaken for a secret and overwritten.
 */
export function catalogEnvKeys(item: CatalogEntry): { secrets: string[]; presets: string[] } {
  const secrets: string[] = []
  const presets: string[] = []
  for (const key of item.env ?? []) {
    const value = item.envDefaults?.[key]
    if (value === undefined) secrets.push(key)
    else presets.push(`${key}=${value}`)
  }
  return { secrets, presets }
}

/** Catalog entries whose name is not taken yet (server names are unique). */
export function availableCatalog(
  catalog: readonly CatalogEntry[],
  servers: readonly Pick<McpServerLike, 'name'>[],
): CatalogEntry[] {
  const taken = new Set(servers.map((s) => s.name))
  return catalog.filter((c) => !taken.has(c.name))
}

// ── Sidebar rows ────────────────────────────────────────────────────────────

/** Row ids of the non-server rows; they never collide with server UUIDs. */
export const BUILTIN_PREFIX = 'builtin:'
export const CATALOG_PREFIX = 'catalog:'

/** `found`: a server found outside Puppeteer (Suggestions tab, see mcpSuggestions.ts). */
export type McpRowKind = 'server' | 'builtin' | 'catalog' | 'found'
export type BuiltinTone = 'success' | 'neutral' | 'warning'

export interface McpRow {
  id: string
  kind: McpRowKind
  name: string
  /** The one-line command (stdio) or URL (http/sse); built-ins: their tool glob. */
  line: string
  description: string
  transport: McpServerTransport | null
  /** Built-ins: injected right now; catalog and found rows: false (not added). */
  enabled: boolean
  /** Built-ins only. */
  tone?: BuiltinTone
  /** Servers only: proposed by an agent, waiting for review. */
  proposed?: boolean
  /** Found rows of a project's own sources: that project's id. */
  project?: string
}

/** What a built-in native server looks like to the screen. */
export interface BuiltinInfo {
  name: string
  tools: string
  tone: BuiltinTone
}

/** `command arg…` for stdio, the URL for http/sse. */
export function serverLine(s: Pick<McpServerLike, 'transport' | 'command' | 'args' | 'url'>): string {
  if (s.transport === 'stdio') return [s.command ?? '', ...(s.args ?? [])].filter(Boolean).join(' ')
  return s.url ?? ''
}

export function serverRow(s: McpServerLike): McpRow {
  return {
    id: s.id,
    kind: 'server',
    name: s.name,
    // A connector has no command / url: its line is the claude.ai name.
    line: s.transport === 'claudeai' ? s.description : serverLine(s),
    description: s.description,
    transport: s.transport,
    enabled: s.enabled,
    proposed: s.proposed === true,
  }
}

export function builtinRow(b: BuiltinInfo, description: string): McpRow {
  return {
    id: BUILTIN_PREFIX + b.name,
    kind: 'builtin',
    name: b.name,
    line: b.tools,
    description,
    transport: null,
    enabled: b.tone === 'success',
    tone: b.tone,
  }
}

export function catalogRow(c: CatalogEntry): McpRow {
  return {
    id: CATALOG_PREFIX + c.name,
    kind: 'catalog',
    name: c.name,
    line: serverLine({ transport: c.transport, command: c.command ?? null, args: c.args ?? [], url: c.url ?? null }),
    description: c.description,
    transport: c.transport,
    enabled: false,
  }
}

export function matchesMcpRow(row: McpRow, search: string): boolean {
  return matchesSearch(haystack(row.name, row.line, row.description), search)
}

export const GROUP_BUILTIN = 'builtin'
export const GROUP_CATALOG = 'catalog'
const TRANSPORT_ORDER: McpServerTransport[] = ['stdio', 'http', 'sse', 'claudeai']

/** The type a row filters as: builtin, a transport, or catalog. */
export function mcpRowType(row: McpRow): string {
  if (row.kind === 'builtin') return GROUP_BUILTIN
  if (row.kind === 'catalog') return GROUP_CATALOG
  return row.transport ?? ''
}

/** The type dropdown's order ('' = all types). */
export const MCP_TYPES: string[] = [GROUP_BUILTIN, ...TRANSPORT_ORDER, GROUP_CATALOG]

export interface McpGroupLabels {
  builtin: string
  transport: (t: McpServerTransport) => string
}

/**
 * Folders of the Managed tab: Built-in, then the user's reviewed servers by transport
 * (stdio, http, sse, claude.ai connectors — a fixed order, not A–Z). Proposals, catalog
 * and found rows belong to Suggestions (`groupSuggestions`) and are left out. Empty
 * folders are dropped; rows keep their input order.
 */
export function groupMcpRows(rows: readonly McpRow[], labels: McpGroupLabels): RowGroup<McpRow>[] {
  const out: RowGroup<McpRow>[] = []
  const push = (key: string, label: string, list: McpRow[]) => {
    if (list.length > 0) out.push({ key, label, rows: list })
  }
  push(GROUP_BUILTIN, labels.builtin, rows.filter((r) => r.kind === 'builtin'))
  for (const t of TRANSPORT_ORDER) {
    push(t, labels.transport(t), rows.filter((r) => r.kind === 'server' && !r.proposed && r.transport === t))
  }
  return out
}

// ── Editor form ─────────────────────────────────────────────────────────────

/**
 * One editable secret row. `existing` marks a key that already has a stored
 * VALUE (never surfaced to the UI); an empty `value` on such a row = keep it.
 */
export interface SecretRow {
  key: string
  value: string
  existing: boolean
  /** What to type when the value is blank (`Bearer …`), from pasted setup text. */
  hint?: string
}

/** Mirrors the store's SecretEntry: omitted `value` = keep the stored one. */
export interface SecretEntryLike {
  key: string
  value?: string
}

export interface McpForm {
  name: string
  description: string
  transport: McpTransport
  command: string
  argsText: string
  url: string
  envRows: SecretRow[]
  headerRows: SecretRow[]
  enabled: boolean
}

export function blankForm(): McpForm {
  return {
    name: '',
    description: '',
    transport: 'stdio',
    command: '',
    argsText: '',
    url: '',
    envRows: [],
    headerRows: [],
    enabled: true,
  }
}

/** A saved server as a form; its secret rows are key-only (`existing`). */
export function formFromServer(
  s: McpServerLike & { transport: McpTransport; env_keys: string[]; header_keys: string[] },
): McpForm {
  return {
    name: s.name,
    description: s.description,
    transport: s.transport,
    command: s.command ?? '',
    argsText: (s.args ?? []).join('\n'),
    url: s.url ?? '',
    // A proposal's keys are names only: nothing is stored for them yet.
    envRows: s.env_keys.map((key) => ({ key, value: '', existing: !s.proposed })),
    headerRows: s.header_keys.map((key) => ({ key, value: '', existing: !s.proposed })),
    enabled: s.enabled,
  }
}

/** Mirrors the store's BlankSecretKeys: a saved server's keys that hold no value. */
export interface BlankSecretKeysLike {
  env: string[]
  headers: string[]
}

/**
 * A saved server's form with its blank keys no longer `existing`, so they ask
 * for a value instead of showing "stored" (a catalog stub saves keys empty).
 */
export function markBlankRows(form: McpForm, blank: BlankSecretKeysLike): McpForm {
  const mark = (rows: SecretRow[], keys: readonly string[]) =>
    rows.map((r) => (r.existing && keys.includes(r.key) ? { ...r, existing: false } : r))
  return { ...form, envRows: mark(form.envRows, blank.env), headerRows: mark(form.headerRows, blank.headers) }
}

/**
 * A new draft copied from a saved server. Stored secret VALUEs can't be read
 * back, so the keys come over with empty values for the user to fill in.
 */
export function duplicateForm(form: McpForm, name: string): McpForm {
  const fresh = (rows: SecretRow[]) => rows.map((r) => ({ key: r.key, value: '', existing: false }))
  return { ...form, name, envRows: fresh(form.envRows), headerRows: fresh(form.headerRows) }
}

/** The store's PastedServer: a server read from pasted setup text, values blank when to fill in. */
export interface PastedServerLike {
  name: string
  transport: McpTransport
  command: string | null
  args: string[]
  url: string | null
  env: { key: string; value: string; hint: string | null }[]
  headers: { key: string; value: string; hint: string | null }[]
}

/** A new draft from pasted setup text, renamed `<name>-2`, `-3`, … when the name is taken. */
export function formFromPasted(server: PastedServerLike, taken: readonly string[]): McpForm {
  const used = new Set(taken)
  let name = server.name
  for (let i = 2; used.has(name); i++) name = `${server.name}-${i}`
  const rows = (values: PastedServerLike['env']): SecretRow[] =>
    values.map((v) => ({ key: v.key, value: v.value, existing: false, ...(v.hint ? { hint: v.hint } : {}) }))
  return {
    ...blankForm(),
    name,
    transport: server.transport,
    command: server.command ?? '',
    argsText: server.args.join('\n'),
    url: server.url ?? '',
    envRows: rows(server.env),
    headerRows: rows(server.headers),
  }
}

/** `<name>-copy`, `<name>-copy-2`, … — the first one not taken. */
export function copyName(name: string, taken: readonly string[]): string {
  const used = new Set(taken)
  let candidate = `${name}-copy`
  for (let i = 2; used.has(candidate); i++) candidate = `${name}-copy-${i}`
  return candidate
}

export function isRemote(transport: McpTransport): boolean {
  return transport === 'http' || transport === 'sse'
}

/** One arg per non-blank line, trimmed. */
export function parseArgs(text: string): string[] {
  return text
    .split('\n')
    .map((a) => a.trim())
    .filter((a) => a.length > 0)
}

/** Backend secret entries: an existing key left blank omits `value` (keep stored). */
export function toSecretEntries(rows: readonly SecretRow[]): SecretEntryLike[] {
  return rows
    .filter((r) => r.key.trim().length > 0)
    .map((r) => (r.existing && r.value === '' ? { key: r.key.trim() } : { key: r.key.trim(), value: r.value }))
}

/** The create/update payload (minus `id`): only the transport-relevant fields. */
export function formPayload(form: McpForm) {
  const stdio = form.transport === 'stdio'
  const remote = isRemote(form.transport)
  return {
    name: form.name.trim(),
    description: form.description,
    transport: form.transport,
    command: stdio ? form.command.trim() : null,
    args: stdio ? parseArgs(form.argsText) : [],
    url: remote ? form.url.trim() : null,
    env: stdio ? toSecretEntries(form.envRows) : [],
    headers: remote ? toSecretEntries(form.headerRows) : [],
    enabled: form.enabled,
  }
}

/** An i18n key under `mcp.editor.validation` + its params. */
export interface FormError {
  key: string
  params?: Record<string, string>
}

/** Just the command / URL a connection test needs. */
export function validateTarget(form: Pick<McpForm, 'transport' | 'command' | 'url'>): FormError | null {
  if (form.transport === 'stdio') {
    return form.command.trim() ? null : { key: 'commandRequired' }
  }
  return form.url.trim() ? null : { key: 'urlRequired', params: { transport: form.transport } }
}

export function validateForm(form: McpForm): FormError | null {
  const name = form.name.trim()
  if (!name) return { key: 'nameRequired' }
  if (!/^[a-zA-Z0-9_-]+$/.test(name)) return { key: 'nameFormat' }
  const target = validateTarget(form)
  if (target) return target
  const rows = isRemote(form.transport) ? form.headerRows : form.envRows
  const seen = new Set<string>()
  for (const r of rows) {
    const k = r.key.trim()
    if (!k) return { key: 'keyEmpty' }
    if (seen.has(k)) return { key: 'duplicateKey', params: { key: k } }
    seen.add(k)
  }
  return validateHintedValues(form)
}

/**
 * A row from pasted setup text whose value is still blank: it has a hint, so the
 * server needs it (a missing token would only fail later, at the first run).
 */
export function validateHintedValues(form: Pick<McpForm, 'transport' | 'envRows' | 'headerRows'>): FormError | null {
  const rows = isRemote(form.transport) ? form.headerRows : form.envRows
  const blank = rows.find((r) => r.hint && !r.value.trim())
  return blank ? { key: 'valueRequired', params: { key: blank.key.trim(), hint: blank.hint ?? '' } } : null
}

/**
 * Comparable snapshot for the dirty check (kept in memory only). `withEnabled`
 * false leaves the switch out: a saved server's enabled state applies at once.
 */
export function formSnapshot(form: McpForm, withEnabled: boolean): string {
  return JSON.stringify({ ...form, enabled: withEnabled ? form.enabled : null })
}

export type SetupEngine = 'claude' | 'codex'

/**
 * What "Add with AI" asks on `engine` before the user changes it: that engine's
 * default model and default account (Settings). An empty model or account is the
 * engine's own default (no default account: `~/.claude` / the shared Codex login).
 */
export function setupTargetFor(
  engine: SetupEngine,
  models: Record<SetupEngine, string>,
  accounts: Record<SetupEngine, readonly { id: string; is_default: boolean }[]>,
): { engine: SetupEngine; model: string; accountId: string } {
  return {
    engine,
    model: models[engine],
    accountId: accounts[engine].find((a) => a.is_default)?.id ?? '',
  }
}
