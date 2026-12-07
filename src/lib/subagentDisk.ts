// Sub-agents read from disk for the agents panel (UX-113). The panel lists
// the loaded entries (lib/subagentList), which are only a window of the log;
// the backend also scans the whole run log for Agent calls
// (`get_run_subagent_records`), and the rows only that scan has join the list.
// A sub-agent with no steps loaded shows those of its own transcript
// (`get_subagent_transcript`), whose last text is its final answer. Free of
// Vue / `@/` imports so it can be unit-tested with `node --test`.
import { isActive, type SubagentRow } from './subagentList.ts'

interface EntryLike {
  kind: string
  text?: string
}

// Active first; then a bare background task (newest), the loaded cards, the older ones only on disk.
function rank(r: SubagentRow): [number, number, number] {
  const group = r.card !== undefined ? 1 : r.diskCard !== undefined ? 0 : 2
  return [Number(isActive(r.state)), group, r.card ?? r.diskCard ?? 0]
}

/**
 * The loaded rows plus the whole log's rows they lack (by key), which keep no
 * card to jump to (`diskCard` instead). One of those replaces the bare
 * background-task row of the same task.
 */
export function withDiskRows(rows: SubagentRow[], diskRows: readonly SubagentRow[]): SubagentRow[] {
  const loaded = new Set(rows.map((r) => r.key))
  // A read from before the Agent call was written lists its task as a bare row (UX-118).
  const loadedTasks = new Set(rows.filter((r) => r.card !== undefined).map((r) => r.taskId).filter(Boolean))
  const added = diskRows
    .filter((d) => !loaded.has(d.key) && !(d.taskId && loadedTasks.has(d.taskId)))
    .map((d) => ({ ...d, card: undefined, diskCard: d.card }))
  if (!added.length) return rows
  const covered = new Set(added.map((d) => d.taskId).filter(Boolean))
  const kept = rows.filter((r) => r.card !== undefined || !r.taskId || !covered.has(r.taskId))
  return [...kept, ...added].sort((a, b) => {
    const [x, y] = [rank(a), rank(b)]
    return y[0] - x[0] || y[1] - x[1] || y[2] - x[2]
  })
}

/** A row only the whole log has is still going: it gets no progress from the loaded entries. */
export function diskRowsRunning(rows: readonly SubagentRow[]): boolean {
  return rows.some((r) => r.diskCard !== undefined && isActive(r.state))
}

/** Indices of a transcript's entries that show as steps: tool calls, thinking, text. */
export function transcriptSteps(entries: readonly EntryLike[]): number[] {
  const out: number[] = []
  entries.forEach((e, i) => {
    if (e.kind === 'tool' || e.kind === 'thinking' || e.kind === 'text') out.push(i)
  })
  return out
}

/** The sub-agent's final answer: the last text of its transcript. */
export function transcriptAnswer(entries: readonly EntryLike[]): string {
  for (let i = entries.length - 1; i >= 0; i--) {
    const e = entries[i]
    if (e.kind === 'text' && e.text?.trim()) return e.text
  }
  return ''
}
