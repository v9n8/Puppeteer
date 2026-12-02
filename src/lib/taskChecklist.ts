// The agent's checklist rebuilt from Claude Code's task tools (UX-101). The CLI
// Puppeteer bundles has no `TodoWrite` any more: the agent plans with
// `TaskCreate` (one task per call) and `TaskUpdate` (by id), so the list is the
// sum of those calls over the whole log, not one call's input; a `TaskList`
// result is the CLI's whole list and resets it (FX-17). Puppeteer has the log on
// screen, so the list is rebuilt from it rather than kept on its own.
// Kept free of Vue / Tauri / `@/` imports so it can be unit-tested with `node --test`.
import type { TodoItem, TodoStatus } from './todoChecklist.ts'
import { parseTaskList } from './taskToolCard.ts'

/** The parts of a stream entry this file reads (a subset of `StreamEntry`). */
export interface TaskEntry {
  kind: string
  name?: string
  input?: unknown
  result?: { content?: string; is_error?: boolean }
}

// The id lives only in the result text ("Task #1 created successfully: …"):
// the log keeps the result's content, not the CLI's structured `toolUseResult`.
const CREATED_RE = /Task #([\w-]+) created/i

const lower = (name: string | undefined) => (name || '').toLowerCase()
const asObj = (v: unknown) => (v && typeof v === 'object' ? (v as Record<string, unknown>) : {})
// One line, and no tag that would end the composer's <session_checklist> block early.
const oneLine = (raw: unknown) =>
  typeof raw === 'string' ? raw.replace(/<\/?session_checklist>/g, '').replace(/\s+/g, ' ').trim() : ''

function asStatus(raw: unknown): TodoStatus {
  return raw === 'in_progress' || raw === 'completed' ? raw : 'pending'
}

/** `TaskCreate` / `TaskUpdate` / `TaskList`: the calls the checklist is built from. */
export function isTaskTool(name: string | undefined): boolean {
  const n = lower(name)
  return n === 'taskcreate' || n === 'taskupdate' || n === 'tasklist'
}

interface Task { id: string | null; content: string; status: TodoStatus }

function replay(entries: readonly TaskEntry[]): Task[] | null {
  const tasks: Task[] = []
  let created = false
  for (const e of entries) {
    if (e.kind !== 'tool' || e.result?.is_error) continue
    const n = lower(e.name)
    const input = asObj(e.input)
    if (n === 'tasklist') {
      // The CLI's whole list: it stands in for creates made in history not loaded.
      // Text of another shape (e.g. "No tasks found") leaves the list as it is.
      const rows = parseTaskList(e.result?.content ?? '')
      if (!rows.length) continue
      created = true
      tasks.splice(0, tasks.length, ...rows.map((r) => ({ id: r.id, content: oneLine(r.subject), status: r.status })))
    } else if (n === 'taskcreate') {
      const content = oneLine(input.subject)
      if (!content) continue
      created = true
      // Still running: no id yet, shown as pending until its result comes back.
      const id = CREATED_RE.exec(e.result?.content ?? '')?.[1] ?? null
      const same = id === null ? -1 : tasks.findIndex((t) => t.id === id)
      if (same >= 0) tasks.splice(same, 1)
      tasks.push({ id, content, status: 'pending' })
    } else if (n === 'taskupdate') {
      // An id the log never created (made in history not loaded): leave the list alone.
      const at = tasks.findIndex((t) => t.id === String(input.taskId ?? ''))
      if (at < 0) continue
      if (input.status === 'deleted') {
        tasks.splice(at, 1)
        continue
      }
      if (input.status !== undefined) tasks[at].status = asStatus(input.status)
      const subject = oneLine(input.subject)
      if (subject) tasks[at].content = subject
    }
  }
  return created ? tasks : null
}

/** The task list as of the end of `entries`; null when no `TaskCreate` is in them. */
export function taskChecklist(entries: readonly TaskEntry[]): TodoItem[] | null {
  return replay(entries)?.map(({ content, status }) => ({ content, status })) ?? null
}

/** Each known task's subject by id, for the `TaskUpdate` cards in the log. */
export function taskSubjects(entries: readonly TaskEntry[]): Map<string, string> {
  const out = new Map<string, string>()
  for (const e of entries) {
    if (e.kind !== 'tool' || e.result?.is_error) continue
    const n = lower(e.name)
    const input = asObj(e.input)
    if (n === 'tasklist') {
      for (const r of parseTaskList(e.result?.content ?? '')) out.set(r.id, oneLine(r.subject))
      continue
    }
    const subject = oneLine(input.subject)
    if (!subject) continue
    const id = n === 'taskcreate' ? CREATED_RE.exec(e.result?.content ?? '')?.[1]
      : n === 'taskupdate' ? String(input.taskId ?? '') : undefined
    if (id) out.set(id, subject)
  }
  return out
}

export type TaskUpdateAction = 'completed' | 'started' | 'deleted' | 'updated'

/** What a `TaskUpdate` card says: the change and the task's subject (or `#id`). */
export function taskUpdateView(input: unknown, subjects: ReadonlyMap<string, string>): { action: TaskUpdateAction; subject: string } {
  const o = asObj(input)
  const id = String(o.taskId ?? '')
  const subject = oneLine(o.subject) || subjects.get(id) || `#${id}`
  const action: TaskUpdateAction = o.status === 'completed' ? 'completed'
    : o.status === 'in_progress' ? 'started'
      : o.status === 'deleted' ? 'deleted' : 'updated'
  return { action, subject }
}
