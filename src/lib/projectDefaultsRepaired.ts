// A catalog scan cleared project default models the CLI no longer offers
// (src-tauri/src/commands/models/project_defaults.rs): those projects now follow
// the app's default. Pure, unit-tested with
// `node --test src/lib/__tests__/projectDefaultsRepaired.test.mjs`.

/** Backend event (`project_defaults::EVENT`), once per engine with cleared projects. */
export const PROJECT_DEFAULTS_REPAIRED_EVENT = 'models:project_defaults_repaired'

export interface RepairedProject {
  id: string
  name: string
  /** The model the project had saved. */
  from: string
}

export interface ProjectDefaultsRepaired {
  engine: 'claude' | 'codex'
  projects: RepairedProject[]
}

const isText = (v: unknown): v is string => typeof v === 'string' && v !== ''

function parseProject(raw: unknown): RepairedProject | null {
  if (!raw || typeof raw !== 'object') return null
  const { id, name, from } = raw as Record<string, unknown>
  if (!isText(id) || typeof name !== 'string' || !isText(from)) return null
  return { id, name, from }
}

/** The event payload, its malformed rows dropped; null when it is not one. */
export function parseRepaired(payload: unknown): ProjectDefaultsRepaired | null {
  if (!payload || typeof payload !== 'object') return null
  const { engine, projects } = payload as Record<string, unknown>
  if ((engine !== 'claude' && engine !== 'codex') || !Array.isArray(projects)) return null
  return { engine, projects: projects.map(parseProject).filter((p): p is RepairedProject => p !== null) }
}

/** "Client (claude-opus-4-1), Web (claude-sonnet-4)": the toast's list. */
export function repairedNames(repaired: ProjectDefaultsRepaired): string {
  return repaired.projects.map((p) => `${p.name || p.id} (${p.from})`).join(', ')
}
