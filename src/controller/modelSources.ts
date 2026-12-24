/**
 * The verified model catalog parts of a Host's `engine_model_options` frame
 * (`remote::model_options`): one eligible list per usable source, the projects'
 * saved overrides and the app's default engine. All optional: an older Host
 * sends none, and then nothing is offered from them. Pure, so `node --test`
 * covers it.
 */
import { isCatalogWindow, type FetchedModel } from '../lib/engineOptions.ts'

export interface ModelSource {
  engine: 'claude' | 'codex'
  /** null = the Host's native CLI profile. */
  account_id: string | null
  models: FetchedModel[]
  default_model: string | null
  reported_default: string | null
}

/** A project's saved overrides for new sessions; null follows the app value. */
export interface ProjectDefaults {
  engine: string | null
  model_claude: string | null
  model_codex: string | null
  claude_account_id: string | null
  codex_account_id: string | null
}

export interface ModelSourceFields {
  model_sources?: ModelSource[]
  project_defaults?: Record<string, ProjectDefaults>
  default_engine?: string
}

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null)
const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
/** `effort_levels` with its string entries; absent (or none left) stays absent. */
const stringList = (v: unknown) => {
  const levels = Array.isArray(v) ? v.filter((l): l is string => typeof l === 'string') : []
  return levels.length ? { effort_levels: levels } : {}
}

/** Rows with a string value and label; one bad row does not cost the others. */
export function parseFetchedModels(v: unknown): FetchedModel[] {
  return (Array.isArray(v) ? v : [])
    .filter(isObject)
    .filter((m) => typeof m.value === 'string' && typeof m.label === 'string')
    .map((m) => ({
      value: m.value as string,
      label: m.label as string,
      ...(typeof m.description === 'string' ? { description: m.description } : {}),
      ...stringList(m.effort_levels),
      ...(isCatalogWindow(m.context_window) ? { context_window: m.context_window } : {}),
    }))
}

function parseSource(v: unknown): ModelSource | null {
  if (!isObject(v) || (v.engine !== 'claude' && v.engine !== 'codex')) return null
  return {
    engine: v.engine,
    account_id: str(v.account_id),
    models: parseFetchedModels(v.models),
    default_model: str(v.default_model),
    reported_default: str(v.reported_default),
  }
}

function parseProjectDefaults(v: unknown): Record<string, ProjectDefaults> {
  const out: Record<string, ProjectDefaults> = {}
  if (!isObject(v)) return out
  for (const [id, d] of Object.entries(v)) {
    if (!isObject(d)) continue
    out[id] = {
      engine: str(d.engine),
      model_claude: str(d.model_claude),
      model_codex: str(d.model_codex),
      claude_account_id: str(d.claude_account_id),
      codex_account_id: str(d.codex_account_id),
    }
  }
  return out
}

/** The catalog fields of a frame; absent ones stay absent. */
export function parseModelSources(o: Record<string, unknown>): ModelSourceFields {
  return {
    ...(Array.isArray(o.model_sources)
      ? { model_sources: o.model_sources.map(parseSource).filter((s): s is ModelSource => s !== null) }
      : {}),
    ...(isObject(o.project_defaults) ? { project_defaults: parseProjectDefaults(o.project_defaults) } : {}),
    ...(typeof o.default_engine === 'string' ? { default_engine: o.default_engine } : {}),
  }
}
