// Where each item of the composer's `/` palette comes from, for its badges:
// Global (~/.claude, usable in every project), the project's own copy, or a
// plugin. Built from the `library_scan` results of both scopes; a plugin's
// skills are not on that disk, so an unscanned `plugin:name` is told by its colon.
// The same scans top up a new session's list (mergeDiskSlashNames) until its CLI sends one.
import type { DiskItem } from './libraryDisk.ts'

export interface SlashScopeEntry {
  scope: 'global' | 'project'
  description: string
  /** A project item that shadows a Global one with the same name. */
  alsoGlobal: boolean
}
export type SlashScopeIndex = Map<string, SlashScopeEntry>
// `prompt`: a Codex custom prompt (lib/codexSlash).
export type SlashBadge = 'global' | 'plugin' | 'prompt' | null
export interface SlashRow {
  name: string
  badge: SlashBadge
  tip: string
}

/** Only skills and commands are typed after `/`; rules and agents never are. */
function isSlashItem(item: DiskItem, engine: 'claude' | 'codex'): boolean {
  return item.engine === engine && (item.kind === 'skill' || item.kind === 'command')
}

/**
 * A session without a CLI list yet: the cached names first, in their order, then every
 * skill / command of the engine on disk (Global and project) not already listed, sorted by name.
 * No engine picked yet → the cache as is: unlike a badge, a wrong-engine list item would be typed.
 */
export function mergeDiskSlashNames(
  cached: readonly string[],
  globalItems: readonly DiskItem[],
  projectItems: readonly DiskItem[],
  engine: string,
): string[] {
  if (engine !== 'claude' && engine !== 'codex') return [...cached]
  const seen = new Set(cached)
  const extras: string[] = []
  for (const item of [...globalItems, ...projectItems]) {
    if (!isSlashItem(item, engine) || seen.has(item.name)) continue
    seen.add(item.name)
    extras.push(item.name)
  }
  // Code-unit order, not localeCompare, so the list is the same on every machine.
  extras.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))
  return [...cached, ...extras]
}

/** The project copy wins a name clash, as the CLI loads it over the Global one. */
export function slashScopeIndex(
  globalItems: readonly DiskItem[],
  projectItems: readonly DiskItem[],
  engine: string,
): SlashScopeIndex {
  const want = engine === 'codex' ? 'codex' : 'claude'
  const index: SlashScopeIndex = new Map()
  for (const item of globalItems) {
    if (!isSlashItem(item, want)) continue
    index.set(item.name, { scope: 'global', description: item.description ?? '', alsoGlobal: false })
  }
  for (const item of projectItems) {
    if (!isSlashItem(item, want)) continue
    const prev = index.get(item.name)
    // A project skill and command may share a name; the Global note must survive the second one.
    const alsoGlobal = prev !== undefined && (prev.scope === 'global' || prev.alsoGlobal)
    index.set(item.name, { scope: 'project', description: item.description ?? '', alsoGlobal })
  }
  return index
}

/** Project items and built-ins (`compact`) carry no badge: only what reaches every project does. */
export function slashBadge(name: string, index: SlashScopeIndex): SlashBadge {
  const hit = index.get(name)
  if (hit) return hit.scope === 'global' ? 'global' : null
  return name.includes(':') ? 'plugin' : null
}

/** Description, plus `alsoGlobalText` on its own line when alsoGlobal; '' → no tooltip. */
export function slashNameTip(entry: SlashScopeEntry | undefined, alsoGlobalText: string): string {
  return [entry?.description ?? '', entry?.alsoGlobal ? alsoGlobalText : ''].filter(Boolean).join('\n')
}

/** One row per name, in the given order (the matched list). */
export function slashRows(names: readonly string[], index: SlashScopeIndex, alsoGlobalText: string): SlashRow[] {
  return names.map((name) => ({
    name,
    badge: slashBadge(name, index),
    tip: slashNameTip(index.get(name), alsoGlobalText),
  }))
}
