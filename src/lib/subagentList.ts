// The sub-agents of the run on screen, one row each, for the agents panel
// (UX-111). A row comes from an Agent card in the loaded entries, or from a
// live background sub-agent whose card is outside them (the backend's task
// list, lib/backgroundTasks). A sub-agent started by a sub-agent counts in its
// parent's row, as lib/subagentGroups puts its work in that card. Free of Vue /
// `@/` imports so it can be unit-tested with `node --test`.
import { isAgentToolName, latestSubagentTool, subagentStepCount, type SubagentGroups } from './subagentGroups.ts'
import { taskDoing, type TaskDoing } from './taskActivity.ts'
import { subagentTier } from './subagentModel.ts'
import type { BgTask } from './backgroundTasks.ts'
import type { TaskProgress } from './streamEvents.ts'

interface EntryLike {
  kind: string
  id?: string
  name?: string
  input?: unknown
  result?: { content?: string; is_error?: boolean }
  sub?: boolean
  task?: TaskProgress
  elapsedSecs?: number
  agentModel?: string
}

/** `stale`: running, but nothing about it changed for a while (lib/subagentQuiet). */
export type SubagentState = 'running' | 'stale' | 'done' | 'error' | 'stopped'

/** Still going: running, or running with no news. */
export const isActive = (s: SubagentState) => s === 'running' || s === 'stale'

export interface SubagentRow {
  /** The Agent call's id, or `task:<task id>` for a task with no card loaded. */
  key: string
  /** Index of the Agent card in the entries; none for a task with no card loaded. */
  card?: number
  /** Index of its card in the whole run log's sub-agent records, when only those have it (lib/subagentDisk). */
  diskCard?: number
  type: string
  description: string
  state: SubagentState
  /** Runs in the background (`run_in_background`, or the CLI's own choice): it outlives its turn and can be stopped. */
  background: boolean
  taskId?: string
  /** Epoch ms the app first saw its background task: a clock that survives a reload. */
  startedAt?: number
  durationMs?: number
  steps: number
  toolUses?: number
  tokens?: number
  /** What it is doing while it runs (lib/taskActivity), else its latest tool. */
  doing?: TaskDoing
  /** How long a `stale` row has shown no change. */
  quietMs?: number
  /** Its model and the effort its call asked for (lib/subagentModel); unknown for a task with no card loaded. */
  model?: string
  effort?: string
}

export interface SubagentListContext {
  /** The run is live (its process is up): a call without an end may still be running. */
  live: boolean
  /** The backend's live background tasks; empty when none or not live. */
  bgTasks: readonly BgTask[]
}

const str = (v: unknown) => (typeof v === 'string' ? v : '')
const isSubagentTask = (t: BgTask) => t.subagentType !== null || t.taskType === 'local_agent'

function stateOf(task: TaskProgress | undefined, e: EntryLike, background: boolean, live: boolean): SubagentState {
  if (task?.done) return task.status === 'failed' ? 'error' : task.status === 'stopped' ? 'stopped' : 'done'
  // A background call's result only says it launched; the task's notification ends it.
  if (background) return live ? 'running' : 'stopped'
  if (e.result) return e.result.is_error ? 'error' : 'done'
  return live ? 'running' : 'stopped'
}

/** Running rows first, then the newest first (a row with no card loaded counts as newest). */
export function subagentRows(
  entries: readonly EntryLike[],
  groups: Pick<SubagentGroups, 'childrenOf' | 'grouped'>,
  { live, bgTasks }: SubagentListContext,
): SubagentRow[] {
  const tasks = bgTasks.filter(isSubagentTask)
  const used = new Set<string>()
  const rows: SubagentRow[] = []
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i]
    if (e.kind !== 'tool' || !e.id || e.sub || groups.grouped.has(i) || !isAgentToolName(e.name)) continue
    const input = (e.input && typeof e.input === 'object' ? e.input : {}) as Record<string, unknown>
    const description = str(input.description)
    // The CLI also backgrounds a call that did not ask: its task start says so (UX-115).
    const background = input.run_in_background === true || e.task?.backgrounded === true
    // Before its first progress a background card has no task id: its description finds the task.
    const bg = e.task?.taskId
      ? tasks.find((t) => t.taskId === e.task?.taskId)
      : background ? tasks.find((t) => !used.has(t.taskId) && t.description === description) : undefined
    if (bg) used.add(bg.taskId)
    const state = stateOf(e.task, e, background, live)
    const children = groups.childrenOf.get(i)
    const latest = state === 'running' ? latestSubagentTool(entries, children) : ''
    rows.push({
      key: e.id,
      card: i,
      type: str(input.subagent_type),
      description,
      state,
      background,
      taskId: e.task?.taskId ?? bg?.taskId,
      startedAt: bg?.startedAt,
      durationMs: e.task?.durationMs ?? (e.elapsedSecs ? e.elapsedSecs * 1000 : undefined),
      steps: children ? subagentStepCount(entries, children) : 0,
      toolUses: e.task?.toolUses,
      tokens: e.task?.tokens,
      doing: state === 'running' ? taskDoing(e.task) ?? (latest ? { text: latest, isSummary: false } : undefined) : undefined,
      ...subagentTier(e),
    })
  }
  for (const t of tasks) {
    if (used.has(t.taskId) || rows.some((r) => r.taskId === t.taskId)) continue
    rows.push({
      key: `task:${t.taskId}`,
      type: t.subagentType ?? '',
      description: t.description,
      state: 'running',
      background: true,
      taskId: t.taskId,
      startedAt: t.startedAt,
      steps: 0,
    })
  }
  const order = (r: SubagentRow) => r.card ?? Number.MAX_SAFE_INTEGER
  return rows.sort((a, b) => Number(b.state === 'running') - Number(a.state === 'running') || order(b) - order(a))
}
