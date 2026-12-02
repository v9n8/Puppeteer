// The `TodoWrite` card in the run log (components/StreamLog.vue): the call's list
// as written, blank rows and unknown statuses included, for the read-only view.
// Moved out of StreamLog.vue as is, to make room there for the task tools' card (UX-101).

export interface TodoWriteItem { content: string; status: string }

const asObj = (v: unknown): Record<string, unknown> => (v && typeof v === 'object' ? (v as Record<string, unknown>) : {})
const asStr = (v: unknown): string => (typeof v === 'string' ? v : '')

export function isTodoTool(name: string): boolean {
  return (name || '').toLowerCase() === 'todowrite'
}
export function todoItems(input: unknown): TodoWriteItem[] {
  const raw = asObj(input).todos
  if (!Array.isArray(raw)) return []
  return (raw as unknown[]).map((t) => ({ content: asStr(asObj(t).content), status: asStr(asObj(t).status) || 'pending' }))
}
export function todoStats(input: unknown): { done: number; total: number } {
  const items = todoItems(input)
  return { done: items.filter((t) => t.status === 'completed').length, total: items.length }
}
