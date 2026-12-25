// MCP servers Puppeteer does not manage, blocked in a session (backend
// `run:mcp_blocked:{id}`): the sidecar denied a call to one of its tools, or the
// engine still started it. The servers Puppeteer meant to pass but left out at
// start (`skipped`, e.g. a claude.ai connector whose profile's last check did not
// report it, a stdio server whose command is not on this machine) come as one
// list per start on `run:mcp_skipped:{id}`, the newest replacing the one before,
// each with why (`skip_reason`, plus the command or package in `detail`). The session shows them in a small notice; these pure
// helpers keep the list it reads. Free of Vue / `@/` imports so they can be
// unit-tested with `node --test`.

export type McpBlockedReason = 'call' | 'no_provenance' | 'loaded' | 'skipped'

/** Why a server was left out at start (backend `runs::mcp_blocked::SKIP_*`). */
export type McpSkipReason = 'command_missing' | 'install_failed' | 'engine_unsupported' | 'connector_name_taken' | 'connector_unavailable'

const SKIP_REASONS: readonly McpSkipReason[] = ['command_missing', 'install_failed', 'engine_unsupported', 'connector_name_taken', 'connector_unavailable']

interface McpBlockedReport {
  server: string
  source: string
  reason: McpBlockedReason
  skipReason?: McpSkipReason
  detail?: string
}

export interface McpBlockedEntry {
  /** Server name as the other tool's config wrote it (untrusted text). */
  server: string
  /** Where the engine says it came from: `claudeai`, `user`, `project`, `plugin`… */
  source: string
  /** Denied calls to its tools; 0 when it was only seen loaded. */
  calls: number
  /** A server Puppeteer manages, left out of the session at start. */
  skipped?: true
  /** Why it was left out; absent from an older app. */
  skipReason?: McpSkipReason
  /** The command or npm package the reason names. */
  detail?: string
  /** Its calls were denied because the Claude CLI did not say where the server
   *  came from (an older CLI blocks every MCP tool, Puppeteer's own included). */
  noProvenance?: true
}

/** The backend's report as the store keeps it; null when unusable. */
export function readMcpBlocked(raw: unknown): McpBlockedReport | null {
  if (!raw || typeof raw !== 'object') return null
  const o = raw as Record<string, unknown>
  if (typeof o.server !== 'string' || !o.server) return null
  const report: McpBlockedReport = {
    server: o.server,
    source: typeof o.source === 'string' && o.source ? o.source : 'unknown',
    reason: o.reason === 'loaded' || o.reason === 'skipped' || o.reason === 'no_provenance' ? o.reason : 'call',
  }
  if (report.reason !== 'skipped') return report
  const skipReason = SKIP_REASONS.find((r) => r === o.skip_reason)
  if (skipReason) report.skipReason = skipReason
  if (typeof o.detail === 'string' && o.detail) report.detail = o.detail
  return report
}

/** The i18n key saying why `entry` was left out; null when the backend sent no reason. */
export function skipReasonKey(entry: Pick<McpBlockedEntry, 'skipReason' | 'detail'>): string | null {
  if (!entry.skipReason) return null
  if (entry.skipReason === 'command_missing' && !entry.detail) return 'run.mcpSkipReason.commandEmpty'
  return `run.mcpSkipReason.${entry.skipReason}`
}

/** `list` with one more report: one entry per server and source, in the order
 *  first seen, counting the denied calls. */
export function addMcpBlocked(list: McpBlockedEntry[], raw: unknown): McpBlockedEntry[] {
  const report = readMcpBlocked(raw)
  if (!report) return list
  const noProvenance = report.reason === 'no_provenance'
  const call = report.reason === 'call' || noProvenance ? 1 : 0
  const at = list.findIndex((e) => e.server === report.server && e.source === report.source)
  if (at < 0) {
    const entry: McpBlockedEntry = { server: report.server, source: report.source, calls: call }
    if (report.reason === 'skipped') entry.skipped = true
    if (report.skipReason) entry.skipReason = report.skipReason
    if (report.detail) entry.detail = report.detail
    if (noProvenance) entry.noProvenance = true
    return [...list, entry]
  }
  return list.map((e, i) => (i === at ? { ...e, calls: e.calls + call, ...(noProvenance ? { noProvenance: true as const } : {}) } : e))
}

/** `list` with every report of `raw`. Anything but an array leaves `list` as it
 *  is; a report seen already is not added twice. */
export function addMcpBlockedAll(list: McpBlockedEntry[], raw: unknown): McpBlockedEntry[] {
  return Array.isArray(raw) ? raw.reduce<McpBlockedEntry[]>(addMcpBlocked, list) : list
}

/** The servers one start of a run left out (backend `run:mcp_skipped:{id}` and
 *  `list_run_mcp_skipped`); `start` grows with every start, 0 = none known.
 *  Null when unusable. */
export function readMcpSkipped(raw: unknown): { start: number; servers: unknown[] } | null {
  if (!raw || typeof raw !== 'object') return null
  const o = raw as Record<string, unknown>
  if (typeof o.start !== 'number' || !Array.isArray(o.servers)) return null
  return { start: o.start, servers: o.servers }
}

/** `list` with its left-out servers replaced by `servers`: a later start may pass
 *  a server an earlier one left out. Only `skipped` reports are taken. */
export function replaceMcpSkipped(list: McpBlockedEntry[], servers: unknown[]): McpBlockedEntry[] {
  const skipped = servers.filter((s) => readMcpBlocked(s)?.reason === 'skipped')
  return addMcpBlockedAll(list.filter((e) => !e.skipped), skipped)
}

/**
 * What the notice offers for one blocked server, by the MCP list's server of the
 * same name (proposals not counted): Puppeteer manages it but this project has it
 * off (`enable`), it is off app-wide (`app_off`: turn it on in Settings first, a
 * project cannot), or the project already has it on (`next_session`: a session
 * takes its servers at start). Null: not managed — import it from Suggestions.
 * A server left out at start (`skipped`) is Puppeteer's own: nothing to offer.
 */
export type BlockedFix =
  | { kind: 'enable'; serverId: string }
  | { kind: 'app_off'; serverId: string }
  | { kind: 'next_session' }
  | null

export interface ProjectServerLike {
  id: string
  name: string
  enabled: boolean
  enabled_for_project: boolean
  proposed?: boolean
}

export function blockedFix(entry: Pick<McpBlockedEntry, 'server' | 'skipped'>, servers: readonly ProjectServerLike[]): BlockedFix {
  if (entry.skipped) return null
  const server = servers.find((s) => !s.proposed && s.name === entry.server)
  if (!server) return null
  if (!server.enabled) return { kind: 'app_off', serverId: server.id }
  return server.enabled_for_project ? { kind: 'next_session' } : { kind: 'enable', serverId: server.id }
}
