// Where a model is the default (Settings › Model, V3-63): the "in use" badges of a
// model row, and the place each `DefaultChange` of `save_enabled_models` names.
// The model a default moves to is NOT worked out here: the backend reports it
// (model_policy/save.rs), so the Save dialog shows exactly what will be written.
// The same goes for the routing table rows the save moves (`routingMoveLines`).

import { changeText, type RoutingChange } from './routing.ts'

export type ModelEngine = 'claude' | 'codex'

/** A place that names a default model. */
export type ModelUsePlace = 'sessionDefault' | 'fallback' | 'translate' | 'subagent' | 'project'

export interface ModelUse {
  place: ModelUsePlace
  projectId?: string
  projectName?: string
}

/** The settings keys read here (a subset of `get_settings`). */
export interface UsageSettings {
  claude_model?: string
  codex_model?: string
  claude_fallback_model?: string
  codex_fallback_model?: string
  translate_model?: string
  translate_codex_model?: string
}

export interface UsageProject {
  id: string
  name: string
  session_defaults?: { model_claude?: string | null; model_codex?: string | null } | null
}

/** Model id → the places that use it, per engine. Blank values (the engine picks) name no model. */
export function modelDefaultsUsage(
  settings: UsageSettings | null | undefined,
  projects: readonly UsageProject[],
): Record<ModelEngine, Record<string, ModelUse[]>> {
  const out: Record<ModelEngine, Record<string, ModelUse[]>> = { claude: {}, codex: {} }
  const add = (engine: ModelEngine, id: string | null | undefined, use: ModelUse) => {
    const m = id?.trim()
    if (!m) return
    const list = (out[engine][m] ??= [])
    if (!list.some((u) => u.place === use.place && u.projectId === use.projectId)) list.push(use)
  }
  const s = settings ?? {}
  add('claude', s.claude_model, { place: 'sessionDefault' })
  add('codex', s.codex_model, { place: 'sessionDefault' })
  for (const id of (s.claude_fallback_model ?? '').split(',')) add('claude', id, { place: 'fallback' })
  add('codex', s.codex_fallback_model, { place: 'fallback' })
  add('claude', s.translate_model, { place: 'translate' })
  add('codex', s.translate_codex_model, { place: 'translate' })
  for (const p of projects) {
    const use = { place: 'project' as const, projectId: p.id, projectName: p.name }
    add('claude', p.session_defaults?.model_claude, use)
    add('codex', p.session_defaults?.model_codex, use)
  }
  return out
}

/** One default `save_enabled_models` moves (model_policy/save.rs `DefaultChange`). */
export interface DefaultChange {
  /** The setting key, or `project.<column>`. */
  place: string
  from: string
  /** '' = the engine picks, a project follows Settings, a fallback is off, a sub-agent runs on the session's model ({@link blankTargetKey}). */
  to: string
  project_id?: string
  project_name?: string
}

/** Where a change lands in the UI: the place's kind and the Settings section that edits it, if any. */
export function defaultChangePlace(change: DefaultChange): { place: ModelUsePlace; section?: 'ai' | 'translate' } {
  switch (change.place) {
    case 'claude_model':
    case 'codex_model':
      return { place: 'sessionDefault', section: 'ai' }
    case 'claude_fallback_model':
    case 'codex_fallback_model':
      return { place: 'fallback', section: 'ai' }
    case 'translate_model':
    case 'translate_codex_model':
      return { place: 'translate', section: 'translate' }
    case 'claude_subagent_model':
      return { place: 'subagent', section: 'ai' }
    default:
      return { place: 'project' }
  }
}

/** The engine a global change is named after, so the two session defaults and the two fallbacks read apart. */
export function defaultChangeEngine(change: DefaultChange): ModelEngine | undefined {
  switch (change.place) {
    case 'claude_model':
    case 'claude_fallback_model':
      return 'claude'
    case 'codex_model':
    case 'codex_fallback_model':
      return 'codex'
    default:
      return undefined
  }
}

/** The i18n key that names a change's `to` when it is '' (what '' means depends on the place). */
export function blankTargetKey(change: DefaultChange): string {
  switch (defaultChangePlace(change).place) {
    case 'project':
      return 'settings.model.save.followSettings'
    case 'fallback':
      return 'settings.ai.fallbackOff'
    case 'subagent':
      return 'settings.ai.sameAsSession'
    default:
      return 'settings.ai.modelDefault'
  }
}

/** What `save_enabled_models` returns (model_policy/save.rs `ModelMoves`). */
export interface ModelMoves {
  defaults: DefaultChange[]
  routing: RoutingChange[]
}

/** The routing rows a save moves, worded as Settings › Routing words them; empty → the dialog hides the section. */
export function routingMoveLines(routing: readonly RoutingChange[] | null | undefined): string[] {
  return (routing ?? []).map(changeText)
}
