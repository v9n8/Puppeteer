/**
 * Live output of a running Bash command (backend `run:task_output:{id}`): the
 * parts the sidecar reads from the file the CLI writes the output to, while the
 * command runs. Shown in the Bash card until the real result replaces it; kept
 * in memory only, capped per command.
 *
 * Pure: the line buffer, and which commands are still live as the run's events
 * come in (`applyRunEvent`). The store keeps one state per run.
 */

/** Lines and characters kept per command; the oldest lines go first. */
export const MAX_LINES = 2000
export const MAX_CHARS = 262_144
/** Lines the compact view shows. */
export const COMPACT_LINES = 20
/** Stands for "earlier output was skipped" (the command wrote faster than it was read). */
export const SKIPPED_MARK = '\u0000skipped'

export interface LineBuffer {
  /** Finished lines, `\r` progress already applied. */
  lines: string[]
  /** The line still being written, raw (a trailing `\r` is kept for a `\r\n` cut between parts). */
  partial: string
}

export interface TaskOutputPart {
  taskId: string
  toolUseId: string
  text: string
  skipped: boolean
}

export interface TaskOutputState {
  /** Bash commands the run started, by tool use id. */
  tasks: Map<string, { taskId: string; background: boolean }>
  /** The live output of each command still running, by tool use id. */
  buffers: Map<string, LineBuffer>
  /** Commands whose result came: a part read just before it is dropped. */
  closed: Set<string>
}

export const emptyBuffer = (): LineBuffer => ({ lines: [], partial: '' })

export function createTaskOutputState(buffers: Map<string, LineBuffer> = new Map()): TaskOutputState {
  return { tasks: new Map(), buffers, closed: new Set() }
}

/** What a terminal shows of a line: the text after its last carriage return. */
function shownLine(raw: string): string {
  const line = raw.replace(/\r+$/, '')
  return line.slice(line.lastIndexOf('\r') + 1)
}

/** The unfinished line, without the progress a later `\r` already overwrote. */
function compactPartial(raw: string): string {
  const cr = /\r$/.test(raw)
  const line = shownLine(raw)
  return (line.length > MAX_CHARS ? line.slice(-MAX_CHARS) : line) + (cr ? '\r' : '')
}

/** `buf` with `text` added. `skipped`: output before `text` was left out. */
export function appendChunk(buf: LineBuffer, text: string, skipped = false): LineBuffer {
  const lines = [...buf.lines]
  let partial = buf.partial
  if (skipped) {
    if (shownLine(partial)) lines.push(shownLine(partial))
    lines.push(SKIPPED_MARK)
    partial = ''
  }
  const parts = (partial + text).replace(/\r\n/g, '\n').split('\n')
  partial = compactPartial(parts.pop() ?? '')
  for (const raw of parts) lines.push(shownLine(raw))
  let chars = partial.length + lines.reduce((n, l) => n + l.length + 1, 0)
  let drop = 0
  while (drop < lines.length && (lines.length - drop > MAX_LINES || chars > MAX_CHARS)) {
    chars -= lines[drop].length + 1
    drop++
  }
  return { lines: drop ? lines.slice(drop) : lines, partial }
}

/** Every line held, the unfinished one last. */
export function allLines(buf: LineBuffer): string[] {
  const open = shownLine(buf.partial)
  return open ? [...buf.lines, open] : buf.lines
}

/** The last `n` lines, for the compact view. */
export function lastLines(buf: LineBuffer, n = COMPACT_LINES): string[] {
  return allLines(buf).slice(-n)
}

/** A `run:task_output` payload, or null when it is not one. */
export function readTaskOutput(payload: unknown): TaskOutputPart | null {
  if (!payload || typeof payload !== 'object') return null
  const p = payload as Record<string, unknown>
  if (typeof p.task_id !== 'string' || typeof p.tool_use_id !== 'string' || typeof p.text !== 'string') return null
  return { taskId: p.task_id, toolUseId: p.tool_use_id, text: p.text, skipped: p.skipped === true }
}

function close(state: TaskOutputState, toolUseId: string) {
  state.buffers.delete(toolUseId)
  state.closed.add(toolUseId)
}

/** Follow one run event: a command's start, and the events that end its live output. */
export function applyRunEvent(state: TaskOutputState, ev: unknown) {
  if (!ev || typeof ev !== 'object') return
  const e = ev as Record<string, unknown>
  if (e.type === 'system' && e.subtype === 'task_started') {
    if (e.task_type === 'local_bash' && typeof e.task_id === 'string' && typeof e.tool_use_id === 'string') {
      state.tasks.set(e.tool_use_id, { taskId: e.task_id, background: e.is_backgrounded === true })
    }
  } else if (e.type === 'system' && e.subtype === 'task_notification') {
    for (const [toolUseId, task] of state.tasks) if (task.taskId === e.task_id) close(state, toolUseId)
  } else if (e.type === 'result') {
    // A background command runs on after the turn; its output stays until it ends.
    for (const toolUseId of [...state.buffers.keys(), ...state.tasks.keys()]) {
      if (!state.tasks.get(toolUseId)?.background) close(state, toolUseId)
    }
  } else if (e.type === 'user') {
    const content = (e.message as { content?: unknown } | undefined)?.content
    if (!Array.isArray(content)) return
    for (const block of content as { type?: unknown; tool_use_id?: unknown }[]) {
      if (block?.type !== 'tool_result' || typeof block.tool_use_id !== 'string') continue
      const task = state.tasks.get(block.tool_use_id)
      if (task ? !task.background : state.buffers.has(block.tool_use_id)) close(state, block.tool_use_id)
    }
  }
}

/** Add a live part, unless its command already ended. */
export function applyChunk(state: TaskOutputState, payload: unknown) {
  const part = readTaskOutput(payload)
  if (!part || state.closed.has(part.toolUseId)) return
  state.buffers.set(part.toolUseId, appendChunk(state.buffers.get(part.toolUseId) ?? emptyBuffer(), part.text, part.skipped))
}
