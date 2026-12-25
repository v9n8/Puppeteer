// Trash screen tabs (TrashView): one tab for sessions and projects (lib/trash),
// one per group of data kinds (lib/trashKinds). Pure functions, tested in
// __tests__/trashTabs.test.mjs.

import { foldText } from './commandPalette.ts'
import { trashTotals, type TrashEntry, type TrashGroup, type TrashSort } from './trash.ts'
import { TRASH_KIND_TAB, type PurgeKindOutcome, type TrashItem, type TrashKind, type TrashKindTab } from './trashKinds.ts'

export const TRASH_TABS = ['sessions', 'notes', 'threads', 'schedules', 'config'] as const
export type TrashTab = (typeof TRASH_TABS)[number]
/** Per-tab counts; `null`: the tab's source failed to load, so its number is unknown. */
export type TrashTabCounts = Record<TrashTab, number | null>

/** The stored tab, or the first one. */
export function parseTrashTab(value: string | null | undefined): TrashTab {
  return (TRASH_TABS as readonly string[]).includes(value ?? '') ? (value as TrashTab) : 'sessions'
}

/** The tab a kind is listed in; a kind this build does not know goes to `config`. */
export function tabOfKind(kind: string): TrashKindTab {
  return Object.prototype.hasOwnProperty.call(TRASH_KIND_TAB, kind) ? TRASH_KIND_TAB[kind as TrashKind] : 'config'
}

export function itemsOfTab(items: TrashItem[], tab: TrashKindTab): TrashItem[] {
  return items.filter((item) => tabOfKind(item.kind) === tab)
}

/**
 * Narrows items to `query` (accents and case ignored) in their names. In the
 * `config` tab, which mixes kinds, the kind label (`labelOf`) matches too.
 */
export function filterTrashItems(items: TrashItem[], query: string, labelOf: (kind: string) => string): TrashItem[] {
  const needle = foldText(query.trim())
  if (!needle) return items
  return items.filter(
    (item) =>
      foldText(item.name).includes(needle) ||
      (tabOfKind(item.kind) === 'config' && foldText(labelOf(item.kind)).includes(needle)),
  )
}

function time(iso: string): number {
  const ms = Date.parse(iso)
  return Number.isNaN(ms) ? 0 : ms
}

/** Items in the shared sort order; equal times keep a stable order by id. */
export function sortTrashItems(items: TrashItem[], sort: TrashSort): TrashItem[] {
  const field = sort.startsWith('deleted') ? 'deleted_at' : 'created_at'
  const dir = sort.endsWith('-asc') ? 1 : -1
  return [...items].sort((a, b) => dir * (time(a[field]) - time(b[field])) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
}

/**
 * The sessions tab's number: trashed sessions + trashed projects. While
 * searching, the matched session rows + the trashed projects of the matched blocks.
 */
export function sessionsTabCount(groups: TrashGroup[], entries: TrashEntry[], searching: boolean): number {
  if (!searching) {
    const { projects, sessions } = trashTotals(groups)
    return projects + sessions
  }
  return entries.reduce((n, e) => n + e.group.sessions.length + (e.full.projectTrashed ? 1 : 0), 0)
}

export function tabCounts(src: { sessions: number | null; items: TrashItem[] | null }): TrashTabCounts {
  const { items } = src
  const count = (tab: TrashKindTab) => (items === null ? null : itemsOfTab(items, tab).length)
  return { sessions: src.sessions, notes: count('notes'), threads: count('threads'), schedules: count('schedules'), config: count('config') }
}

/** Everything in the Trash that is known (a failed source adds nothing). */
export function tabsTotal(counts: TrashTabCounts): number {
  return TRASH_TABS.reduce((n, tab) => n + (counts[tab] ?? 0), 0)
}

export function nonEmptyTabs(counts: TrashTabCounts): TrashTab[] {
  return TRASH_TABS.filter((tab) => (counts[tab] ?? 0) > 0)
}

/** The kinds present, first seen first: what a bulk purge of these items has to go through. */
export function kindsOfItems(items: TrashItem[]): TrashKind[] {
  return [...new Set(items.map((item) => item.kind))]
}

/**
 * What a purge deletes, taken in one go before its confirm: the count the
 * confirm states and what then goes come from the same lists, so a reload
 * while the confirm is open cannot widen the purge.
 */
export interface TrashPurgeTargets {
  /** Session blocks to purge. */
  groups: TrashGroup[]
  /** Kinds to purge whole. */
  kinds: TrashKind[]
  /** Per-tab numbers of what goes (0 outside the scope, `null` for a skipped tab). */
  counts: TrashTabCounts
  /** Tabs in the scope left alone because their source failed to load. */
  skipped: TrashTab[]
}

/** The targets of a one-tab purge or of Empty trash (`all`); a `null` source failed to load. */
export function purgeTargets(
  scope: TrashTab | 'all',
  src: { groups: TrashGroup[] | null; items: TrashItem[] | null },
): TrashPurgeTargets {
  const inScope = (tab: TrashTab) => scope === 'all' || scope === tab
  const known = tabCounts({ sessions: src.groups ? sessionsTabCount(src.groups, [], false) : null, items: src.items })
  const counts = { ...known }
  for (const tab of TRASH_TABS) if (!inScope(tab)) counts[tab] = 0
  return {
    groups: src.groups && inScope('sessions') ? src.groups : [],
    kinds: kindsOfItems((src.items ?? []).filter((item) => inScope(tabOfKind(item.kind)))),
    counts,
    skipped: TRASH_TABS.filter((tab) => inScope(tab) && known[tab] === null),
  }
}

/** What a bulk purge left: files the backend could not remove, and the errors of the steps that failed. */
export interface TrashPurgeReport {
  /** Session transcripts left on disk. */
  transcripts: string[]
  /** Other files (kind items) left on disk. */
  files: string[]
  errors: string[]
}

export interface TrashPurgers {
  /** Purges session blocks; resolves to the transcripts it could not remove. */
  groups: (groups: TrashGroup[]) => Promise<string[]>
  /** Purges every item of one kind; resolves to the files it could not remove and the items that failed. */
  kind: (kind: TrashKind) => Promise<Pick<PurgeKindOutcome, 'leftovers' | 'errors'>>
}

/** Purges the targets step by step; a failing step is reported and the others still run, keeping what they left behind. */
export async function purgeTrash(targets: Pick<TrashPurgeTargets, 'groups' | 'kinds'>, purgers: TrashPurgers): Promise<TrashPurgeReport> {
  const report: TrashPurgeReport = { transcripts: [], files: [], errors: [] }
  if (targets.groups.length) {
    try {
      report.transcripts.push(...(await purgers.groups(targets.groups)))
    } catch (e) {
      report.errors.push(String(e))
    }
  }
  for (const kind of targets.kinds) {
    try {
      const purged = await purgers.kind(kind)
      report.files.push(...purged.leftovers)
      report.errors.push(...purged.errors)
    } catch (e) {
      report.errors.push(String(e))
    }
  }
  return report
}

export type TrashPurgeNotice =
  | { type: 'error'; text: string }
  | { type: 'leftovers'; paths: string[]; transcriptsOnly: boolean }
  | { type: 'skipped'; tabs: TrashTab[]; afterErrors: boolean }
  | { type: 'done' }

/** Joins error lines, one line per distinct error with its count, so 40 items failing the same way do not flood the toast. */
function countedLines(lines: string[]): string {
  const counts = new Map<string, number>()
  for (const line of lines) counts.set(line, (counts.get(line) ?? 0) + 1)
  return [...counts].map(([line, n]) => (n > 1 ? `${line} (×${n})` : line)).join('\n')
}

/**
 * The toasts after a bulk purge: errors, files left on disk and skipped tabs each get one; "done" only when there is none.
 * `afterErrors`: some step failed, so the skipped notice must not claim the rest was emptied.
 */
export function purgeNotices(report: TrashPurgeReport, skipped: TrashTab[] = []): TrashPurgeNotice[] {
  const notices: TrashPurgeNotice[] = []
  if (report.errors.length) notices.push({ type: 'error', text: countedLines(report.errors) })
  const paths = [...report.transcripts, ...report.files]
  if (paths.length) notices.push({ type: 'leftovers', paths, transcriptsOnly: report.files.length === 0 })
  if (skipped.length) notices.push({ type: 'skipped', tabs: skipped, afterErrors: report.errors.length > 0 })
  return notices.length ? notices : [{ type: 'done' }]
}
