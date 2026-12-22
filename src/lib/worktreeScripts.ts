// Worktree setup / cleanup commands of a project (src-tauri/src/conductor/worktree_scripts.rs):
// the backend shapes and the pure helpers of the project section, the worker card badge and
// the Processes card (tested in __tests__/worktreeScripts.test.mjs). Kept free of Vue / Tauri /
// `@/` imports. The backend validates every save; the checks here only warn early.

export const WORKTREE_FEATURE = 'orchestration.conductor_worktree'

/** `{ projectId }` → WorktreeScriptsView. */
export const CMD_WORKTREE_SCRIPTS_GET = 'worktree_scripts_get'
/** `{ projectId, phase, scripts: ScriptInput[] }` → the saved Script[]. Replaces the phase's list; runs nothing. */
export const CMD_WORKTREE_SCRIPTS_SAVE = 'worktree_scripts_save'
/** → ScriptRunView[], newest first. */
export const CMD_WORKTREE_SCRIPT_RUNS = 'worktree_script_runs'
/** `{ id }` → ScriptLog (the end of the run's log). */
export const CMD_WORKTREE_SCRIPT_LOG = 'worktree_script_log'
/** Payload: ScriptRunView, when a run starts or ends. */
export const WORKTREE_SCRIPTS_EVENT = 'worktree-scripts:changed'

export type ScriptPhase = 'setup' | 'cleanup'
export const PHASES: readonly ScriptPhase[] = ['setup', 'cleanup']

export const DEFAULT_TIMEOUT_S: Record<ScriptPhase, number> = { setup: 600, cleanup: 120 }
export const MAX_TIMEOUT_S = 900
/** Commands per phase (as the backend allows). */
export const MAX_PER_PHASE = 20
/** Runs the list keeps (as the backend does). */
export const MAX_RUNS = 50

export interface Script {
  id: string
  position: number
  /** One program, or with `use_shell` the whole command line. */
  program: string
  args: string[]
  use_shell: boolean
  timeout_s: number
  ignore_error: boolean
}

export interface ScriptInput {
  program: string
  args: string[]
  use_shell: boolean
  timeout_s: number
  ignore_error: boolean
}

/** The shell shell mode uses on this machine; `quote` is how the preview quotes the line. */
export interface ShellView {
  program: string
  args: string[]
  quote: 'posix' | 'windows'
}

export interface WorktreeScriptsView {
  setup: Script[]
  cleanup: Script[]
  shell: ShellView
  default_timeout_s: Record<ScriptPhase, number>
  max_timeout_s: number
}

export type RunState = 'running' | 'done' | 'failed' | 'timed_out'

export interface ScriptRunView {
  id: string
  worker_id: string
  project_id: string
  phase: ScriptPhase
  state: RunState
  started_at: string
  finished_at: string | null
  summary: string | null
  log: string
}

export interface ScriptLog {
  text: string
  truncated: boolean
}

/** One command being edited; `argsText` holds one argument per line. */
export interface ScriptDraft {
  key: number
  program: string
  argsText: string
  use_shell: boolean
  timeout_s: number
  ignore_error: boolean
}

let lastKey = 0
function nextKey(): number {
  lastKey += 1
  return lastKey
}

export function newScript(phase: ScriptPhase): ScriptDraft {
  return { key: nextKey(), program: '', argsText: '', use_shell: false, timeout_s: DEFAULT_TIMEOUT_S[phase], ignore_error: false }
}

/** Characters only a shell understands (the backend refuses them without shell mode). */
const SHELL_CHARS = new Set(['|', '&', ';', '<', '>', '`', '$', "'", '"'])

/**
 * The first character in `s` that needs shell mode, or null. A line break or another control
 * character is returned as '↵'.
 */
export function shellCharIn(s: string): string | null {
  for (const c of s) {
    if (SHELL_CHARS.has(c)) return c
    if (c < ' ' || c === '\x7f') return '↵'
  }
  return null
}

/** One argument per line; spaces inside a line stay. Trailing empty lines are dropped. */
export function argsFromText(text: string): string[] {
  const args = text.split(/\r?\n/)
  while (args.length > 0 && args[args.length - 1] === '') args.pop()
  return args
}

export function argsToText(args: readonly string[]): string {
  return args.join('\n')
}

export function fromScripts(scripts: readonly Script[]): ScriptDraft[] {
  return scripts.map((s) => ({
    key: nextKey(),
    program: s.program,
    argsText: argsToText(s.args),
    use_shell: s.use_shell,
    timeout_s: s.timeout_s,
    ignore_error: s.ignore_error,
  }))
}

/** What a save sends: in shell mode the line alone, no arguments. */
export function toInputs(drafts: readonly ScriptDraft[]): ScriptInput[] {
  return drafts.map((d) => ({
    program: d.program.trim(),
    args: d.use_shell ? [] : argsFromText(d.argsText),
    use_shell: d.use_shell,
    timeout_s: Math.round(Number(d.timeout_s)),
    ignore_error: d.ignore_error,
  }))
}

/** Whether the drafts differ from the saved list. */
export function isDirty(drafts: readonly ScriptDraft[], saved: readonly Script[]): boolean {
  const stored = saved.map((s) => ({ program: s.program, args: s.args, use_shell: s.use_shell, timeout_s: s.timeout_s, ignore_error: s.ignore_error }))
  return JSON.stringify(toInputs(drafts)) !== JSON.stringify(stored)
}

const POSIX_SAFE = /^[A-Za-z0-9_\-+=.,/:@%^]+$/

function quote(token: string, style: ShellView['quote']): string {
  if (style === 'posix') {
    return POSIX_SAFE.test(token) ? token : `'${token.replace(/'/g, `'\\''`)}'`
  }
  return token !== '' && !/[\s"]/.test(token) ? token : `"${token.replace(/"/g, '\\"')}"`
}

/** The exact command that will run on this machine, quoted as its shell would read it. */
export function commandPreview(d: Pick<ScriptDraft, 'program' | 'argsText' | 'use_shell'>, shell: ShellView): string {
  const tokens = d.use_shell
    ? [shell.program, ...shell.args, d.program.trim()]
    : [d.program.trim(), ...argsFromText(d.argsText)]
  return tokens.map((t) => quote(t, shell.quote)).join(' ')
}

/** `list` with the item at `from` moved to `to` (both clamped). */
export function moveScript<T>(list: readonly T[], from: number, to: number): T[] {
  const next = list.slice()
  if (from < 0 || from >= next.length) return next
  const [item] = next.splice(from, 1)
  next.splice(Math.max(0, Math.min(to, next.length)), 0, item)
  return next
}

/** `runs` with `run` added or replaced, newest start first, at most MAX_RUNS. */
export function upsertRun(runs: readonly ScriptRunView[], run: ScriptRunView): ScriptRunView[] {
  const next = runs.filter((r) => r.id !== run.id)
  const at = next.findIndex((r) => r.started_at < run.started_at)
  next.splice(at === -1 ? next.length : at, 0, run)
  return next.slice(0, MAX_RUNS)
}

/** The worker's newest run of a phase. */
export function latestRun(runs: readonly ScriptRunView[], workerId: string, phase: ScriptPhase): ScriptRunView | null {
  return runs.find((r) => r.worker_id === workerId && r.phase === phase) ?? null
}

export interface SetupBadge {
  state: RunState
  tone: 'info' | 'success' | 'destructive'
  labelKey: string
  canViewLog: boolean
}

/** The worker card's setup line; null when setup never ran for it in this app session. */
export function setupBadge(run: ScriptRunView | null): SetupBadge | null {
  if (!run) return null
  const tone = run.state === 'running' ? 'info' : run.state === 'done' ? 'success' : 'destructive'
  return { state: run.state, tone, labelKey: `conductor.setup.${run.state}`, canViewLog: true }
}
