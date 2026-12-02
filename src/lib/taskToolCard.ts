// Which of Claude Code's task-tool calls get a card in the run log
// (components/sessions/TaskToolCard.vue) instead of the generic tool card, and
// the list a `TaskList` result holds (UX-108). The checklist itself is built in
// lib/taskChecklist from `TaskCreate` / `TaskUpdate` only.
// Kept free of Vue / Tauri / `@/` imports so it can be unit-tested with `node --test`.
import type { TodoStatus } from './todoChecklist.ts'

const CARD_TOOLS = new Set(['taskcreate', 'taskupdate', 'tasklist', 'taskget'])

export function isTaskCardTool(name: string | undefined): boolean {
  return CARD_TOOLS.has((name || '').toLowerCase())
}

export interface TaskListRow { id: string; status: TodoStatus; subject: string }

// One task per line: "#2 [in_progress] Add function B".
const ROW_RE = /^#([\w-]+) \[([\w-]+)\] (.+)$/

/** The tasks in a `TaskList` result's text; lines of any other shape are skipped. */
export function parseTaskList(content: string): TaskListRow[] {
  const rows: TaskListRow[] = []
  for (const line of content.split(/\r?\n/)) {
    const m = ROW_RE.exec(line.trim())
    if (!m) continue
    const status: TodoStatus = m[2] === 'completed' || m[2] === 'in_progress' ? m[2] : 'pending'
    rows.push({ id: m[1], status, subject: m[3].replace(/\s+/g, ' ').trim() })
  }
  return rows
}
