// What a running sub-agent is doing now, in one line (UX-110): the model's
// progress summary (`agentProgressSummaries`) when the engine sends one, else
// the tool it called last. Shared by the Agent card, the background-task list
// and later the agents panel. Free of Vue / `@/` imports for `node --test`.
import type { TaskProgress } from './streamEvents.ts'

export interface TaskDoing {
  text: string
  /** True when `text` is the model's summary (a sentence), false for a tool name. */
  isSummary: boolean
}

/** Nothing once the task ended: its result says what it did. */
export function taskDoing(task: TaskProgress | undefined): TaskDoing | undefined {
  if (!task || task.done) return undefined
  if (task.summary) return { text: task.summary, isSummary: true }
  if (task.lastTool) return { text: task.lastTool, isSummary: false }
  return undefined
}
