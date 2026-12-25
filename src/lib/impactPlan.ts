// What an operation will do to the records that depend on its target, as the
// backend plans it (src-tauri/src/impact). Field names follow the Rust serde
// shape exactly; the shared fixture src/lib/__tests__/fixtures/impact-plan.json
// pins it on both sides. Pure: no imports, so node --test loads it directly.

export type ImpactKind = 'project' | 'run' | 'schedule' | 'worker' | 'setting' | 'thread' | 'account' | 'mcp_server'

export type ImpactAction =
  | { type: 'move'; from: string; to: string }
  | { type: 'clear' }
  | { type: 'unbind' }
  | { type: 'pause' }
  | { type: 'refuse'; reason_key: string }
  | { type: 'notice'; reason_key: string }

export type ImpactActionType = ImpactAction['type']

export interface ImpactItem {
  kind: ImpactKind
  id: string
  label: string
  project_id: string | null
  action: ImpactAction
  detail_key: string | null
  params: Record<string, string>
}

export interface ImpactPlan {
  op: string
  target_label: string
  items: ImpactItem[]
  blocked: boolean
  fingerprint: string
  restore_note: boolean
}

/** Payload of `impact:applied`: an operation that did not come from this UI changed these items. */
export interface ImpactAppliedPayload {
  op: string
  target_label: string
  count: number
  items: ImpactItem[]
}

/** `projectId` null = the app-wide group; `name` null = no project name resolved. */
export interface ImpactGroup {
  projectId: string | null
  name: string | null
  items: ImpactItem[]
}

export const IMPACT_APPLIED_EVENT = 'impact:applied'
/** Rows the dialog renders; the rest is one "and N more" line, so a huge plan stays fast. */
export const IMPACT_MAX_ROWS = 50

/** App-wide items first, then projects by name (case-insensitive), then unnamed projects by id. */
export function groupByProject(plan: ImpactPlan, projectName?: (projectId: string) => string | undefined): ImpactGroup[] {
  const appWide: ImpactItem[] = []
  const byProject = new Map<string, ImpactItem[]>()
  for (const item of plan.items) {
    if (item.project_id === null) {
      appWide.push(item)
      continue
    }
    const list = byProject.get(item.project_id)
    if (list) list.push(item)
    else byProject.set(item.project_id, [item])
  }
  const projects: ImpactGroup[] = [...byProject].map(([projectId, items]) => ({
    projectId,
    name: projectName?.(projectId) ?? null,
    items,
  }))
  projects.sort((a, b) => {
    if (a.name !== null && b.name !== null) return a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
    if (a.name !== null) return -1
    if (b.name !== null) return 1
    return (a.projectId ?? '').localeCompare(b.projectId ?? '')
  })
  return appWide.length > 0 ? [{ projectId: null, name: null, items: appWide }, ...projects] : projects
}

/** The first `max` rows in group order; groups left with no row are dropped. */
export function capItems(groups: ImpactGroup[], max: number): { groups: ImpactGroup[]; hidden: number } {
  let left = max
  let hidden = 0
  const visible: ImpactGroup[] = []
  for (const group of groups) {
    const shown = group.items.slice(0, Math.max(left, 0))
    hidden += group.items.length - shown.length
    left -= shown.length
    if (shown.length > 0) visible.push({ ...group, items: shown })
  }
  return { groups: visible, hidden }
}

/** The i18n key of an item's default sentence (an item's own `detail_key` wins in the dialog). */
export function actionKey(item: ImpactItem): string {
  return `impact.action.${item.action.type}`
}

/** Item count per action; actions with no item are left out. */
export function summary(plan: ImpactPlan): { total: number; byAction: Partial<Record<ImpactActionType, number>> } {
  const byAction: Partial<Record<ImpactActionType, number>> = {}
  for (const item of plan.items) byAction[item.action.type] = (byAction[item.action.type] ?? 0) + 1
  return { total: plan.items.length, byAction }
}

export function isEmpty(plan: ImpactPlan): boolean {
  return plan.items.length === 0
}

function isRecord(x: unknown): x is Record<string, unknown> {
  return typeof x === 'object' && x !== null
}

/** The `impact:applied` payload, or null when it is not that shape. */
export function parseAppliedPayload(x: unknown): ImpactAppliedPayload | null {
  if (!isRecord(x)) return null
  if (typeof x.op !== 'string' || typeof x.target_label !== 'string') return null
  if (typeof x.count !== 'number' || !Array.isArray(x.items)) return null
  return { op: x.op, target_label: x.target_label, count: x.count, items: x.items as ImpactItem[] }
}

/** Tauri rejects invoke with the backend's plain string; other code throws an Error. */
export function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e)
}

/** The plan changed between preview and apply (src-tauri/src/impact `check_fingerprint`). */
export function isImpactChanged(e: unknown): boolean {
  return errorText(e).startsWith('impact_changed:')
}
