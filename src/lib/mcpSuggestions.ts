// Pure helpers behind the two tabs of Settings › Connections › MCP: "Managed"
// (built-ins and the user's reviewed servers) and "Suggestions" (servers found on
// this machine outside Puppeteer — global, or declared in one project — servers an
// agent proposed, the catalog). Which
// tab a sidebar row belongs to, the Suggestions folders, the count on the tab, and
// the tab's place in the URL (`?tab=suggested`, so other screens can link to it).
import { type RowGroup } from './listGroups.ts'
import { rowAction, type DiscoveryRow, type DiscoveryView, type GoneCopy } from './mcpDiscovery.ts'
import { serverLine, type McpRow, type McpServerTransport } from './mcpRows.ts'

export type McpTab = 'managed' | 'suggested'

/** Row id prefix of a discovery row in the sidebar (never a server UUID or another prefix). */
export const FOUND_PREFIX = 'found:'

export const GROUP_MACHINE = 'machine'
/** Key prefix of a project's "Found in <project>" folder. */
export const GROUP_PROJECT_PREFIX = 'project:'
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
 * Sidebar rows of the servers found outside Puppeteer (global, and each project's
 * own) that still need the user: not managed, blocked or unreadable. A managed copy
 * already sits in the Managed tab, changed since the import or not (its Sync is
 * there, see `changedCopies`). `globalProfile` names
 * the `global` Claude profile on a connector's line, so the same connector of two
 * profiles tells apart.
 */
export function foundRows(rows: readonly DiscoveryRow[], globalProfile: string): McpRow[] {
  return rows
    .filter((r) => r.state !== 'managed' && r.state !== 'changed')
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
        ...(r.scope === 'project' && r.projectId ? { project: r.projectId } : {}),
      }
    })
}

export interface SuggestionLabels {
  machine: string
  /** A project's folder, from its id. */
  project: (projectId: string) => string
  agent: string
  library: string
}

/**
 * Suggestions folders: found on this machine (global), one "found in <project>" per
 * project (A–Z by label), proposed by an agent, the library. Empty ones are dropped.
 */
export function groupSuggestions(rows: readonly McpRow[], labels: SuggestionLabels): RowGroup<McpRow>[] {
  const byProject = new Map<string, McpRow[]>()
  for (const r of rows) {
    if (r.kind !== 'found' || !r.project) continue
    byProject.set(r.project, [...(byProject.get(r.project) ?? []), r])
  }
  const projects = [...byProject.entries()]
    .map(([id, list]) => ({ key: GROUP_PROJECT_PREFIX + id, label: labels.project(id), rows: list }))
    .sort((a, b) => a.label.localeCompare(b.label))
  const groups: RowGroup<McpRow>[] = [
    { key: GROUP_MACHINE, label: labels.machine, rows: rows.filter((r) => r.kind === 'found' && !r.project) },
    ...projects,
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

/**
 * The found row a link names by server name (a session's blocked-server notice):
 * one not managed yet, an importable one first. Null when none is listed.
 */
export function findFoundRow<R extends Pick<DiscoveryRow, 'name' | 'state' | 'importable' | 'serverId'>>(
  rows: readonly R[],
  name: string,
): R | null {
  const named = rows.filter((r) => r.name === name && r.state !== 'managed')
  return named.find((r) => rowAction(r) === 'import') ?? named[0] ?? null
}

/** Managed copies whose source changed since the import, by server id, with their source row. */
export function changedCopies<R extends Pick<DiscoveryRow, 'state' | 'serverId'>>(rows: readonly R[]): Map<string, R> {
  const out = new Map<string, R>()
  for (const r of rows) {
    if (r.state === 'changed' && r.serverId && !out.has(r.serverId)) out.set(r.serverId, r)
  }
  return out
}

/** Managed copies whose source file is gone, by server id. */
export function goneCopies(view: Pick<DiscoveryView, 'gone'> | null | undefined): Map<string, GoneCopy> {
  return new Map((view?.gone ?? []).map((g) => [g.serverId, g]))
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
