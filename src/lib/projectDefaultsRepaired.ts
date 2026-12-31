// A catalog scan cleared project default models the CLI no longer offers
// (src-tauri/src/commands/models/project_defaults.rs): those projects now follow
// the app's default, and schedules pinned to such a model follow their Project. Pure,
// unit-tested with
// `node --test src/lib/__tests__/projectDefaultsRepaired.test.mjs`.

/** Backend event (`project_defaults::EVENT`), once per engine with cleared projects or schedules. */
export const PROJECT_DEFAULTS_REPAIRED_EVENT = 'models:project_defaults_repaired'

export interface RepairedProject {
  id: string
  name: string
  /** The model the project had saved. */
  from: string
}

/** A schedule whose pinned model was cleared; `from` is the model it had pinned. */
export type RepairedSchedule = RepairedProject

export interface ProjectDefaultsRepaired {
  engine: 'claude' | 'codex'
  projects: RepairedProject[]
  schedules: RepairedSchedule[]
}

const isText = (v: unknown): v is string => typeof v === 'string' && v !== ''

function parseProject(raw: unknown): RepairedProject | null {
  if (!raw || typeof raw !== 'object') return null
  const { id, name, from } = raw as Record<string, unknown>
  if (!isText(id) || typeof name !== 'string' || !isText(from)) return null
  return { id, name, from }
}

/** A list of rows, malformed ones dropped; absent = empty; null when it is not a list. */
function parseRows(raw: unknown): RepairedProject[] | null {
  if (raw === undefined) return []
  if (!Array.isArray(raw)) return null
  return raw.map(parseProject).filter((p): p is RepairedProject => p !== null)
}

/** The event payload, its malformed rows dropped; null when it is not one. */
export function parseRepaired(payload: unknown): ProjectDefaultsRepaired | null {
  if (!payload || typeof payload !== 'object') return null
  const raw = payload as Record<string, unknown>
  const { engine } = raw
  if (engine !== 'claude' && engine !== 'codex') return null
  if (raw.projects === undefined && raw.schedules === undefined) return null
  const projects = parseRows(raw.projects)
  const schedules = parseRows(raw.schedules)
  if (!projects || !schedules) return null
  return { engine, projects, schedules }
}

const names = (rows: RepairedProject[]) => rows.map((p) => `${p.name || p.id} (${p.from})`).join(', ')

/** "Client (claude-opus-4-1), Web (claude-sonnet-4)": the toast's list. */
export function repairedNames(repaired: ProjectDefaultsRepaired): string {
  return names(repaired.projects)
}

/** The schedules the same way: "Nightly review (claude-opus-4-1)". */
export function repairedScheduleNames(repaired: ProjectDefaultsRepaired): string {
  return names(repaired.schedules)
}
