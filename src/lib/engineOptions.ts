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

// This file stays free of vue-i18n (the node tests import it directly), so
// `src/i18n/index.ts` hands it the translator once the i18n instance exists.
// Until then, or in a bare node run, the English text below is used.
let translate: ((key: string) => string) | null = null
export function setEngineOptionsTranslator(fn: (key: string) => string): void {
  translate = fn
}
function tr(key: string, fallback: string): string {
  return translate ? translate(key) : fallback
}

// A getter, not a string: the label follows the language chosen after load.
function defaultModelOption(): SelectOption {
  return {
    value: '',
    get label() { return tr('misc.modelOptions.defaultFromSettings', 'Default (from settings)') },
  }
}

// Model choices depend on the engine. Empty value = let the engine/setting decide.
//
// The Claude list is PINNED to exact wire ids rather than family aliases
// (`opus`, `sonnet`, …): an alias silently follows whatever version ships next,
// which is precisely what this list exists to avoid. `[1m]` opts the run into
// the 1M-context beta; the bare id runs at 200K.
//
// This curated table is the base of the Claude list: Settings › Model's scan adds
// the pinned ids the account's CLI offers (`supportedModels()`, see
// `claudeOptions`), while the `[1m]` rows and the context wording stay curated —
// 1M availability cannot be discovered.
export const MODEL_OPTIONS: Record<string, SelectOption[]> = {
  claude: [
    defaultModelOption(),
    { value: 'claude-opus-5-5', label: 'claude-opus-5-5', description: 'Opus 5.5 · 200K context' },
    { value: 'claude-opus-5-5[1m]', label: 'claude-opus-5-5[1m]', description: 'Opus 5.5 · 1M context' },
    { value: 'claude-opus-4-8', label: 'claude-opus-4-8', description: 'Opus 4.8 · 200K context' },
    { value: 'claude-opus-4-8[1m]', label: 'claude-opus-4-8[1m]', description: 'Opus 4.8 · 1M context' },
    { value: 'claude-sonnet-4-6', label: 'claude-sonnet-4-6', description: 'Sonnet 4.6 · 200K context' },
    { value: 'claude-sonnet-4-6[1m]', label: 'claude-sonnet-4-6[1m]', description: 'Sonnet 4.6 · 1M context' },
    // Fable ships 1M as both the default and the maximum — no 200K variant.
    { value: 'claude-fable-5-1', label: 'claude-fable-5-1', description: 'Fable 5.1 · 1M context' },
    { value: 'claude-haiku-4-5', label: 'claude-haiku-4-5', description: 'Haiku 4.5 · 200K context' },
  ],
  codex: [
    defaultModelOption(),
    { value: 'gpt-5.5', label: 'gpt-5.5' },
    { value: 'gpt-5.4', label: 'gpt-5.4' },
    { value: 'gpt-5.3-codex', label: 'gpt-5.3-codex' },
    { value: 'gpt-5.2-codex', label: 'gpt-5.2-codex' },
    { value: 'gpt-5.1-codex-mini', label: 'gpt-5.1-codex-mini' },
  ],
}

/**
 * Flatten the per-engine Claude + Codex lists into ONE grouped picker, so the
 * composer needs a single model pick and no separate engine selector — the
 * engine is implied by the chosen model. The leading entry is the global Default
 * (empty value + empty engine = follow settings); each group is preceded by a
 * non-selectable header. Callers pass lists already annotated for their context
 * (validation marks on desktop, discovered Codex models on both).
 */
export function combinedModelOptions(args: {
  claude: SelectOption[]
  codex: SelectOption[]
  defaultLabel: string
  claudeLabel: string
  codexLabel: string
}): CombinedOption[] {
  const strip = (opts: SelectOption[]) => opts.filter((o) => o.value !== '')
  const out: CombinedOption[] = [{ value: '', engine: '', label: args.defaultLabel }]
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

/** Model options for an engine, falling back to Claude's list. */
export function modelOptionsFor(engine: string): SelectOption[] {
  return MODEL_OPTIONS[engine] ?? MODEL_OPTIONS.claude
}

/** All Claude model ids the Validate button checks — the pinned table minus the
 * "Default (from settings)" placeholder, which names no model. */
export const CLAUDE_MODEL_IDS: string[] = MODEL_OPTIONS.claude
  .map((o) => o.value)
  .filter(Boolean)

/**
 * Keep an already-saved model id selectable even when it is no longer in the
 * table — a family alias from an older build, or a version since dropped.
 * Without this the selector silently rewrites the user's stored choice the
 * first time they open the screen.
 */
export function withCurrentModel(
  options: SelectOption[],
  current: string | null | undefined,
): SelectOption[] {
  const id = current?.trim()
  if (!id || options.some((o) => o.value === id)) return options
  return [...options, { value: id, label: id, description: tr('misc.modelOptions.noLongerOffered', 'No longer offered') }]
}

/**
 * Only the models that are on (Settings › Model, V3-63). "Default" and a Claude
 * family alias (`sonnet`) always stay. The id the select holds (`current`) stays
 * even when it is off, marked "turned off", so opening a picker never rewrites a
 * stored choice (like `withCurrentModel`). `enabled` null = no filtering.
 */
export function filterEnabledOptions<T extends SelectOption>(
  options: T[],
  enabled: EnabledModels | null,
  engine: string,
  current?: string | null,
): T[] {
  const cur = current?.trim() ?? ''
  const out: T[] = []
  for (const o of options) {
    if (!isModelOff(engine, o.value, enabled)) out.push(o)
    else if (o.value === cur) out.push({ ...o, label: `${o.label} · ${tr('settings.model.turnedOff', 'turned off')}` })
  }
  return out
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

/**
 * Codex options: a discovered list is authoritative (it comes from the CLI), so
 * keep only the leading "Default" option and replace the curated models with it.
 * With nothing discovered, return the curated fallback unchanged.
 */
export function codexOptions(base: SelectOption[], fetched: FetchedModel[]): SelectOption[] {
  if (!fetched.length) return base
  const defaultOpt = base.find((o) => o.value === '') ?? { value: '', label: base[0]?.label ?? '' }
  return [
    defaultOpt,
    ...fetched.map((m) =>
      m.description ? { value: m.value, label: m.label, description: m.description } : { value: m.value, label: m.label },
    ),
  ]
}

const DATED_SUFFIX = /-\d{8}$/
const ONE_M_SUFFIX = '[1m]'

/**
 * Claude options: the discovered pinned ids merged with the curated table. A
 * dated id whose undated form is curated (`claude-haiku-4-5-20251001`) becomes
 * that curated row. Discovered order first (the CLI's `/model` order); a curated
 * row replaces the discovered one (keeps its description) and its curated `[1m]`
 * row follows it; curated rows the CLI did not list go last, in curated order.
 * No `[1m]` row is made up for a discovered model. Nothing discovered: `base`.
 */
export function claudeOptions(base: SelectOption[], fetched: FetchedModel[]): SelectOption[] {
  if (!fetched.length) return base
  const curated = new Map(base.filter((o) => o.value !== '').map((o) => [o.value, o]))
  const out: SelectOption[] = base.filter((o) => o.value === '')
  const seen = new Set<string>()
  const add = (o: SelectOption) => {
    if (seen.has(o.value)) return
    seen.add(o.value)
    out.push(o)
  }
  for (const m of fetched) {
    const undated = m.value.replace(DATED_SUFFIX, '')
    const id = undated !== m.value && curated.has(undated) ? undated : m.value
    const own = curated.get(id)
    if (!own) {
      add(m.label && m.label !== id ? { value: id, label: id, description: m.label } : { value: id, label: id })
      continue
    }
    add(own)
    const oneM = curated.get(id + ONE_M_SUFFIX)
    if (oneM) add(oneM)
  }
  for (const o of curated.values()) add(o)
  return out
}

/** The effective model list for an engine: Codex's discovered list, or Claude's
 * discovered ids merged with the curated table. This is what both the desktop
 * composer and the remote controller render, so the two never disagree about
 * what is offered. `claude` is optional: an older host sends none. */
export function effectiveModelOptions(
  engine: string,
  discovered: { claude?: FetchedModel[]; codex: FetchedModel[] },
): SelectOption[] {
  const base = modelOptionsFor(engine)
  if (engine === 'codex') return codexOptions(base, discovered.codex)
  // Claude is the fallback engine, so anything unknown gets its list too.
  return claudeOptions(base, discovered.claude ?? [])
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
