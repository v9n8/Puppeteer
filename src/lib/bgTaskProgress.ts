// What each background task is doing (CA-28): the engine's `task_progress`
// lands on the tool call that started the task (lib/streamEvents `TaskProgress`),
// while the background-task list (lib/backgroundTasks) names tasks by their
// `task_id`. This joins the two so the list can show a task's current step and
// tool count. Free of Vue / `@/` imports so it can be unit-tested with `node --test`.
import type { TaskProgress } from './streamEvents.ts'

interface EntryLike {
  kind: string
  task?: TaskProgress
}

/** `task_id` → the latest progress of the call that started that task. */
export function progressByTaskId(entries: readonly EntryLike[]): Map<string, TaskProgress> {
  const byId = new Map<string, TaskProgress>()
  for (const e of entries) {
    if (e.kind === 'tool' && e.task?.taskId) byId.set(e.task.taskId, e.task)
  }
  return byId
}
