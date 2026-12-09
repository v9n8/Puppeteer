// The Codex `/` list with its sources: the sidecar sends `slash_command_meta`
// next to `slash_commands` on system.init, and again as `system/slash_commands`
// when the list changes (a slow list, a refresh). Turned into palette rows
// here; the Controller reads the same events for its list.
import { matchSlashCommands } from './slashPalette.ts'
import type { SlashBadge, SlashRow } from './slashScopes.ts'

export const CMD_REFRESH_CODEX_SLASH = 'refresh_codex_slash'

export type SlashSource = 'builtin' | 'global' | 'project' | 'plugin' | 'prompt'
export interface SlashMeta {
  name: string
  source: SlashSource
  description?: string
  argumentHint?: string
}

const SOURCES: readonly string[] = ['builtin', 'global', 'project', 'plugin', 'prompt']
const optStr = (v: unknown) => (typeof v === 'string' && v ? v : undefined)

/** The event's `slash_command_meta`, malformed entries dropped; undefined when it has none (Claude). */
export function parseSlashMeta(e: Record<string, unknown>): SlashMeta[] | undefined {
  if (!Array.isArray(e.slash_command_meta)) return undefined
  const out: SlashMeta[] = []
  for (const raw of e.slash_command_meta as unknown[]) {
    if (!raw || typeof raw !== 'object') continue
    const m = raw as Record<string, unknown>
    if (typeof m.name !== 'string' || !m.name || typeof m.source !== 'string' || !SOURCES.includes(m.source)) continue
    out.push({ name: m.name, source: m.source as SlashSource, description: optStr(m.description), argumentHint: optStr(m.argumentHint) })
  }
  return out
}

/** An event that carries a `/` list: system.init, or a later system/slash_commands. */
export function isSlashListEvent(p: Record<string, unknown> | null | undefined): p is Record<string, unknown> {
  return !!p && p.type === 'system' && (p.subtype === 'init' || p.subtype === 'slash_commands')
}

// Only what reaches every project is marked; project items and built-ins are not (as slashScopes).
const BADGES: Record<SlashSource, SlashBadge> = { builtin: null, project: null, global: 'global', plugin: 'plugin', prompt: 'prompt' }

/** Palette rows for `query`, in match order; a name listed twice (skill and prompt) gives a row each. */
export function metaSlashRows(meta: readonly SlashMeta[], query: string): SlashRow[] {
  const names = matchSlashCommands([...new Set(meta.map((m) => m.name))], query)
  return names.flatMap((name) => meta.filter((m) => m.name === name).map((m) => ({
    name,
    badge: BADGES[m.source],
    tip: [m.description ?? '', m.argumentHint ?? ''].filter(Boolean).join('\n'),
  })))
}

/**
 * The Controller's list for a Codex run, from an event that carries one with its
 * sources; undefined otherwise, so a Claude run keeps the Host's baseline list.
 */
export function slashCommandsFromEvent(p: Record<string, unknown> | null | undefined): { name: string; description: string | null }[] | undefined {
  if (!isSlashListEvent(p)) return undefined
  return parseSlashMeta(p)?.map((m) => ({ name: m.name, description: m.description ?? null }))
}
