// Pure helpers behind the two tabs of Settings › Connections › MCP: "Managed"
// (built-ins and the user's reviewed servers) and "Suggestions" (servers found on
// this machine outside Puppeteer, servers an agent proposed, the catalog). Which
// tab a sidebar row belongs to, the Suggestions folders, the count on the tab, and
// the tab's place in the URL (`?tab=suggested`, so other screens can link to it).
import { type RowGroup } from './listGroups.ts'
import { rowAction, type DiscoveryRow } from './mcpDiscovery.ts'
import { serverLine, type McpRow, type McpServerTransport } from './mcpRows.ts'

export type McpTab = 'managed' | 'suggested'

/** Row id prefix of a discovery row in the sidebar (never a server UUID or another prefix). */
export const FOUND_PREFIX = 'found:'

export const GROUP_MACHINE = 'machine'
export const GROUP_AGENT = 'agent'
export const GROUP_LIBRARY = 'library'

/** Selection id the old pinned "Global connections" entry used: links to it open Suggestions. */
export const LEGACY_GLOBAL_ID = 'discovery:global'

/** Catalog entries, agent proposals and found servers are suggestions; the rest is managed. */
export function rowTab(row: Pick<McpRow, 'kind' | 'proposed'>): McpTab {
  if (row.kind === 'found' || row.kind === 'catalog') return 'suggested'
  return row.kind === 'server' && row.proposed ? 'suggested' : 'managed'
}

/** The discovery row behind a sidebar id, if it is one. */
export function foundIdOf(rowId: string | null): string | null {
  return rowId?.startsWith(FOUND_PREFIX) ? rowId.slice(FOUND_PREFIX.length) : null
}

function foundTransport(t: DiscoveryRow['transport']): McpServerTransport | null {
  if (t === 'connector') return 'claudeai'
  return t === 'unknown' ? null : t
}

/**
 * Sidebar rows of the global servers found outside Puppeteer that still need the
 * user: not managed, blocked, unreadable, or changed since the import. A managed
 * copy already sits in the Managed tab. `globalProfile` names the `global` Claude
 * profile on a connector's line, so the same connector of two profiles tells apart.
 */
export function foundRows(rows: readonly DiscoveryRow[], globalProfile: string): McpRow[] {
  return rows
    .filter((r) => r.state !== 'managed')
    .map((r) => {
      const line = r.source === 'S1'
        ? `${r.originLabel} · ${r.profile?.label ?? globalProfile}`
        : r.summary
          ? serverLine({ transport: r.summary.transport === 'stdio' ? 'stdio' : 'http', command: r.summary.command, args: r.summary.args, url: r.summary.url })
          : r.originLabel
      return {
        id: FOUND_PREFIX + r.id,
        kind: 'found',
        name: r.name,
        line: line || r.originLabel,
        description: r.originLabel,
        transport: foundTransport(r.transport),
        enabled: false,
      }
    })
}

export interface SuggestionLabels {
  machine: string
  agent: string
  library: string
}

/** Suggestions folders: found on this machine, proposed by an agent, the library. Empty ones are dropped. */
export function groupSuggestions(rows: readonly McpRow[], labels: SuggestionLabels): RowGroup<McpRow>[] {
  const groups: RowGroup<McpRow>[] = [
    { key: GROUP_MACHINE, label: labels.machine, rows: rows.filter((r) => r.kind === 'found') },
    { key: GROUP_AGENT, label: labels.agent, rows: rows.filter((r) => r.kind === 'server' && r.proposed) },
    { key: GROUP_LIBRARY, label: labels.library, rows: rows.filter((r) => r.kind === 'catalog') },
  ]
  return groups.filter((g) => g.rows.length > 0)
}

/** The number on the Suggestions tab: found servers one click can import, plus proposals to review. */
export function suggestionCount(
  found: readonly Pick<DiscoveryRow, 'state' | 'importable' | 'serverId'>[],
  servers: readonly { proposed?: boolean }[],
): number {
  return found.filter((r) => rowAction(r) === 'import').length + servers.filter((s) => s.proposed).length
}

/** `?tab=` of the URL; null when it names no tab (keep the current one). */
export function tabFromQuery(value: unknown): McpTab | null {
  return value === 'suggested' || value === 'managed' ? value : null
}

/** The query that keeps a selection: a draft, or the tab (Managed is the default) and the row. */
export function selectionQuery(sel: { tab: McpTab; id: string | null; isNew: boolean }): Record<string, string> {
  if (sel.isNew) return { new: '1' }
  return { ...(sel.tab === 'suggested' ? { tab: 'suggested' } : {}), ...(sel.id ? { id: sel.id } : {}) }
}
