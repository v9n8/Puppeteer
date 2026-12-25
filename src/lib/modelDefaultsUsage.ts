// Where a model is the default (Settings › Model, V3-63): the "in use" badges of a
// model row. What a save moves is NOT worked out here: the backend plans it
// (model_policy/save_impact.rs) and the impact dialog shows exactly that.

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
