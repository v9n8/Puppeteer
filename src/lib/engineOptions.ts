// Pure data tables for the run composer's engine/model/permission selectors.
//
// Extracted from RunView so both the desktop app AND the remote controller
// (which must stay Tauri-free) can import the same option lists. Keep this file
// dependency-free: no Tauri, no Pinia, no Vue — just data + tiny helpers.

import { isModelOff, type EnabledModels } from './enabledModels.ts'

export interface SelectOption {
  value: string
  label: string
  /** Dimmed second line in the dropdown (AppSelect renders it). */
  description?: string
  /** Shown on hover instead of as a second line. */
  tooltip?: string
}

/** A row in the unified model picker: a concrete model carries the engine it
 * runs on; `header` rows are non-selectable group titles ("Claude" / "Codex"). */
export interface CombinedOption extends SelectOption {
  engine?: string
  header?: boolean
}

/** Only nonempty groups of concrete discovered models belong in the picker. */
export function combinedModelOptions(args: {
  claude: SelectOption[]
  codex: SelectOption[]
  defaultLabel?: string
  claudeLabel: string
  codexLabel: string
}): CombinedOption[] {
  const strip = (opts: SelectOption[]) => opts.filter((o) => o.value !== '')
  const out: CombinedOption[] = []
  const claude = strip(args.claude)
  if (claude.length) {
    out.push({ value: '__group:claude', label: args.claudeLabel, header: true })
    for (const o of claude) out.push({ ...o, engine: 'claude' })
  }
  const codex = strip(args.codex)
  if (codex.length) {
    out.push({ value: '__group:codex', label: args.codexLabel, header: true })
    for (const o of codex) out.push({ ...o, engine: 'codex' })
  }
  return out
}

/** Engine a picked model belongs to, looked up in a combined list. Empty value
 * (Default) returns '' — the caller then falls back to the global default. */
export function engineForModel(model: string, opts: CombinedOption[]): string {
  if (!model) return ''
  return opts.find((o) => !o.header && o.value === model)?.engine || ''
}

// The modes a person can pick, in the order Claude's own Permissions menu lists them.
export const PERMISSION_MODE_CHOICES = ['auto', 'default', 'acceptEdits', 'plan', 'bypassPermissions'] as const

/** The pickable modes, each named alone with its explanation as a tooltip.
 * Takes `t` so this file stays free of vue-i18n. */
export function permissionModeOptions(t: (key: string) => string): SelectOption[] {
  return PERMISSION_MODE_CHOICES.map((mode) => ({
    value: mode,
    label: t(`settings.ai.permModes.${mode}.label`),
    tooltip: t(`settings.ai.permModes.${mode}.hint`),
  }))
}

// Permission modes the backend accepts (mirrors is_valid_permission_mode).
const VALID_PERMISSION_MODES = ['default', 'acceptEdits', 'bypassPermissions', 'plan', 'auto', 'dontAsk']

/**
 * Effective permission mode for a launch, resolved exactly like start_run does
 * for a plain run: the per-run pick, else the global settings default, else
 * "default" (ask via UI). Conductor launches pass it explicitly so the mode
 * shown in the UI is exactly the one the run gets.
 */
export function resolvePermissionMode(
  runChoice: string | null | undefined,
  settingsDefault: string | null | undefined,
): string {
  if (runChoice && VALID_PERMISSION_MODES.includes(runChoice)) return runChoice
  return settingsDefault && VALID_PERMISSION_MODES.includes(settingsDefault) ? settingsDefault : 'default'
}

/** Transitional: callers still pass the saved value, which is never evidence of
 * discovery, so the options come back unchanged. Removed with its last caller. */
export function withCurrentModel(options: SelectOption[], current: string | null | undefined): SelectOption[] {
  void current
  return options
}

/** `options` without the models `enabled` turns off for `engine`. A saved
 * `current` value stays out too: opening a picker never re-adds it. */
export function filterEnabledOptions<T extends SelectOption>(
  options: T[],
  enabled: EnabledModels | null,
  engine: string,
  current?: string | null,
): T[] {
  void current
  return options.filter((o) => !isModelOff(engine, o.value, enabled))
}

/** A model discovered from the account (`codex debug models`, or Claude's
 * `supportedModels()` — then `label` is the CLI's display name). */
export interface FetchedModel {
  value: string
  label: string
  description?: string
  /** Reasoning effort levels the model takes, when its catalog says (Codex). */
  effort_levels?: string[]
}

/** Keep full IDs visible, including when two rows share a display name. */
export function discoveredOptions(rows: FetchedModel[]): SelectOption[] {
  const seen = new Set<string>()
  const result: SelectOption[] = []
  for (const row of rows) {
    const value = row.value.trim()
    if (!value || value === 'default' || seen.has(value)) continue
    seen.add(value)
    const description = row.description || (row.label !== value ? row.label : '')
    result.push(description ? { value, label: value, description } : { value, label: value })
  }
  return result
}

export function effectiveModelOptions(
  engine: string,
  discovered: { claude?: FetchedModel[]; codex: FetchedModel[] },
): SelectOption[] {
  return discoveredOptions(engine === 'codex' ? discovered.codex : engine === 'claude' ? discovered.claude ?? [] : [])
}

/** Reasoning effort levels, lowest first (the Claude Agent SDK's `EffortLevel`).
 * Stored as `default_effort` and sent as a run's `effort_override`; '' = engine decides. */
export const EFFORT_LEVELS = ['low', 'medium', 'high', 'xhigh', 'max'] as const
export type EffortLevel = (typeof EFFORT_LEVELS)[number]

// Claude models without effort / without `xhigh` / without `max`, copied from
// the checks of the CLI bundled with claude-agent-sdk 0.3.319. Any other model,
// a family alias or the engine default takes all five. Same table as
// `claudeEffortLevels` in sidecar/effort-levels.mjs, which the run applies.
const CLAUDE_NO_EFFORT = ['claude-opus-4-0', 'claude-opus-4-1', 'claude-sonnet-4-0', 'claude-sonnet-4-5', 'claude-haiku-4-5']
const CLAUDE_NO_XHIGH = ['claude-opus-4-5', 'claude-opus-4-6', 'claude-sonnet-4-6']
const CLAUDE_NO_MAX = ['claude-opus-4-5']
// Codex (app-server `turn/start` effort) has no `max`.
const CODEX_EFFORT_LEVELS: EffortLevel[] = ['low', 'medium', 'high', 'xhigh']

/** `us.anthropic.claude-sonnet-4-5-20250929-v1:0`, `claude-opus-4-6[1m]` → the bare name. */
function canonicalClaudeModel(model: string): string {
  let m = model.trim().toLowerCase()
  const at = m.indexOf('claude-')
  if (at > 0) m = m.slice(at)
  return m.replace(/\[.*\]$/, '').replace(/[@:].*$/, '').replace(/-v\d+$/, '').replace(/-\d{8}$/, '')
}

export function claudeEffortLevels(model: string | null | undefined): EffortLevel[] {
  const m = canonicalClaudeModel(model ?? '')
  if (m.startsWith('claude-3-') || CLAUDE_NO_EFFORT.includes(m)) return []
  return EFFORT_LEVELS.filter(
    (l) => !(l === 'xhigh' && CLAUDE_NO_XHIGH.includes(m)) && !(l === 'max' && CLAUDE_NO_MAX.includes(m)),
  )
}

/**
 * Effort levels a run on `engine` + `model` can use — what the composer's
 * effort chip offers. Empty = the engine/model takes no effort: hide the chip.
 * Codex uses the discovered catalog's levels for the model when it lists them.
 */
export function effortLevelsFor(
  engine: string,
  model: string | null | undefined,
  discovered: { codex: FetchedModel[] } = { codex: [] },
): EffortLevel[] {
  if (engine === 'codex') {
    const listed = discovered.codex.find((m) => m.value === model)?.effort_levels
    if (!listed?.length) return CODEX_EFFORT_LEVELS
    return CODEX_EFFORT_LEVELS.filter((l) => listed.includes(l))
  }
  return claudeEffortLevels(model)
}
