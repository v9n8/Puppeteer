// The Codex `/` list with its sources: the sidecar sends `slash_command_meta`
// next to `slash_commands` on system.init, and again as `system/slash_commands`
// when the list changes (a slow list, a refresh). Turned into palette rows
// here; the Controller reads the same events for its list (a Claude run's too).
import { matchSlashCommands } from './slashPalette.ts'
import { SIDE_CHAT_SLASH } from './slashCommand.ts'
import type { DiskItem } from './libraryDisk.ts'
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

/** The managed account's Global files are available before its first app-server event. */
export function draftCodexSlashMeta(items: readonly DiskItem[]): SlashMeta[] {
  // sidecar-codex/slash-catalog.mjs RESERVED, kept in step.
  const reserved = new Set(['compact', 'review', 'clear', 'init', 'model', 'effort', 'usage', 'status', 'diff', 'mcp', 'help', 'new', SIDE_CHAT_SLASH])
  const meta: SlashMeta[] = ['compact', 'review'].map((name) => ({ name, source: 'builtin' }))
  const callable = items.filter((item) => !item.error && !item.warning && /^[A-Za-z0-9][\w.:-]*$/.test(item.name))
  const prompts = callable.filter((item) => item.kind === 'command' && !reserved.has(item.name) && !item.name.startsWith('skill:'))
  const promptNames = new Set(prompts.map((item) => item.name))
  for (const item of callable.filter((item) => item.kind === 'skill')) {
    const name = reserved.has(item.name) || promptNames.has(item.name) ? `skill:${item.name}` : item.name
    if (!meta.some((entry) => entry.name === name)) meta.push({ name, source: 'global', description: item.description })
  }
  return meta.concat(prompts.map((item) => ({ name: item.name, source: 'prompt', description: item.description })))
}

/** The desktop composer's Codex rows with `/btw` (the side chat) added once, as a built-in; none in a pop-out. */
export function withSideChatMeta(meta: readonly SlashMeta[], isSessionWindow = false): SlashMeta[] {
  if (isSessionWindow || meta.some((m) => m.name === SIDE_CHAT_SLASH)) return [...meta]
  return [...meta, { name: SIDE_CHAT_SLASH, source: 'builtin' }]
}

/**
 * The Controller's list for a run, from an event that carries one. Codex: the
 * entries with their sources, as sent. Claude (names only): the init's names,
 * deduped in order, so the run shows the CLI's real commands and skills instead
 * of the Host's baseline. Undefined when the event has no list: the run keeps
 * the list it had, else the Host's baseline (before the first init).
 */
export function slashCommandsFromEvent(p: Record<string, unknown> | null | undefined): { name: string; description: string | null }[] | undefined {
  if (!isSlashListEvent(p)) return undefined
  const meta = parseSlashMeta(p)
  if (meta) return meta.map((m) => ({ name: m.name, description: m.description ?? null }))
  if (!Array.isArray(p.slash_commands)) return undefined
  const names = (p.slash_commands as unknown[]).filter((n): n is string => typeof n === 'string' && n !== '')
  return [...new Set(names)].map((name) => ({ name, description: null }))
}

/**
 * The Controller's list from a replayed run log: the last line that carries
 * one, read as a live event is. Undefined when none does (the run keeps its
 * list). Non-JSON and malformed lines are skipped.
 */
export function slashCommandsFromLog(lines: readonly string[]): ReturnType<typeof slashCommandsFromEvent> {
  for (let i = lines.length - 1; i >= 0; i--) {
    const t = lines[i].trim()
    if (!t.startsWith('{')) continue
    let p: Record<string, unknown>
    try {
      p = JSON.parse(t) as Record<string, unknown>
    } catch {
      continue // a malformed history line, as the rate-limit scan
    }
    const list = slashCommandsFromEvent(p)
    if (list) return list
  }
  return undefined
}
