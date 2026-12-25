// The tool calls of the run log (components/StreamLog.vue and its tool cards in
// components/sessions): which card a tool gets and what it shows from its input.
// Kept free of Vue / Tauri / `@/` imports so it can run under `node --test`.
import type { StreamEntry } from './streamEvents.ts'
import { toolFileTarget, toolFileTargets } from './toolFiles.ts'

// Return the file path a tool acts on, or null when the tool isn't file-based.
// Engine-agnostic: Claude's `file_path` and Codex's `fileChange` / `apply_patch`
// payloads both resolve here (see `@/lib/toolFiles`).
export function fileTarget(input: unknown): string | null {
  return toolFileTarget(input)
}

// How many *extra* files the same call touches — Codex can patch several files
// in one `fileChange` item, and only the first fits in the header.
export function extraFileCount(input: unknown): number {
  return Math.max(toolFileTargets(input).length - 1, 0)
}

// Bash-family tools get a dedicated terminal-style renderer (command + output),
// instead of the generic raw-JSON input dump used for other tools.
const BASH_TOOLS = new Set(['bash', 'bashoutput', 'killshell', 'killbash'])
export function isBash(name: string): boolean {
  return BASH_TOOLS.has((name || '').toLowerCase())
}

interface BashInfo {
  command: string
  description: string
  timeout?: number
  background: boolean
}

// Normalize a Bash tool `input` (Claude sends an object with command/description;
// Codex sends `{ command }` where command may itself be an object) into the
// fields the terminal card renders. Memoized per input object: the template
// reads bashInfo several times per entry and the entries array is stable.
const bashInfoCache = new WeakMap<object, BashInfo>()
export function bashInfo(input: unknown): BashInfo {
  if (input && typeof input === 'object') {
    const hit = bashInfoCache.get(input)
    if (hit) return hit
    const info = computeBashInfo(input)
    bashInfoCache.set(input, info)
    return info
  }
  return computeBashInfo(input)
}
function computeBashInfo(input: unknown): BashInfo {
  if (typeof input === 'string') return { command: input, description: '', background: false }
  if (!input || typeof input !== 'object') return { command: String(input ?? ''), description: '', background: false }
  const obj = input as Record<string, unknown>
  const rawCmd = obj.command ?? obj.cmd ?? obj.shell_command ?? ''
  const command = typeof rawCmd === 'string' ? rawCmd : JSON.stringify(rawCmd, null, 2)
  const description = typeof obj.description === 'string' ? obj.description : ''
  const timeout = typeof obj.timeout === 'number' ? obj.timeout : undefined
  const background = obj.run_in_background === true
  return { command, description, timeout, background }
}

// File-editing tools render as a unified diff instead of a raw-JSON dump.
const EDIT_TOOLS = new Set(['edit', 'multiedit', 'write'])
export function isEditTool(name: string): boolean {
  return EDIT_TOOLS.has((name || '').toLowerCase())
}

// Small helpers for structured tool inputs below.
export function asObj(v: unknown): Record<string, unknown> {
  return v && typeof v === 'object' ? (v as Record<string, unknown>) : {}
}
export function asStr(v: unknown): string {
  return typeof v === 'string' ? v : ''
}

// --- Agent (Task): a delegated sub-agent run --------------------------------
export function agentInfo(input: unknown): { subagent: string; description: string; prompt: string } {
  const o = asObj(input)
  return { subagent: asStr(o.subagent_type), description: asStr(o.description), prompt: asStr(o.prompt) }
}

// --- AskUserQuestion --------------------------------------------------------
interface AskOption { label: string; description: string }
interface AskQuestion { question: string; header: string; multiSelect: boolean; options: AskOption[] }
export function isAskUserTool(name: string): boolean {
  return (name || '').toLowerCase() === 'askuserquestion'
}
export function askQuestions(input: unknown): AskQuestion[] {
  const raw = asObj(input).questions
  if (!Array.isArray(raw)) return []
  return raw.map((q) => {
    const qo = asObj(q)
    const options = Array.isArray(qo.options)
      ? (qo.options as unknown[]).map((x) => ({ label: asStr(asObj(x).label), description: asStr(asObj(x).description) })).filter((x) => x.label)
      : []
    return { question: asStr(qo.question), header: asStr(qo.header), multiSelect: qo.multiSelect === true, options }
  })
}

// --- ToolSearch -------------------------------------------------------------
export function isToolSearchTool(name: string): boolean {
  return (name || '').toLowerCase() === 'toolsearch'
}
export function toolSearchQuery(input: unknown): string {
  return asStr(asObj(input).query)
}

// --- Web (fetch/search): render the fetched content as markdown -------------
export function isWebTool(name: string): boolean {
  const n = (name || '').toLowerCase()
  return n === 'webfetch' || n === 'websearch'
}

// --- MCP --------------------------------------------------------------------
export function isMcpTool(name: string): boolean {
  const n = (name || '').toLowerCase()
  return n === 'mcp' || n.startsWith('mcp__')
}
export function titleCaseWords(raw: string): string {
  return raw
    .replace(/[_-]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/\b\w/g, (m) => m.toUpperCase())
}
export function mcpRawParts(name: string): { server: string; action: string } {
  const parts = (name || '').split('__')
  if (parts.length >= 3 && parts[0].toLowerCase() === 'mcp') {
    return { server: parts[1], action: parts.slice(2).join('__') }
  }
  return { server: '', action: '' }
}
export function mcpServerLabel(entry: Extract<StreamEntry, { kind: 'tool' }>): string {
  const inputServer = asStr(asObj(entry.input).serverName)
  return entry.serverDisplayName || inputServer || mcpRawParts(entry.name).server || 'MCP'
}
export function mcpSummary(entry: Extract<StreamEntry, { kind: 'tool' }>): string {
  const input = asObj(entry.input)
  const message = asStr(input.message)
  if (message) return message
  const questions = input.questions
  if (Array.isArray(questions)) {
    const first = asStr(asObj(questions[0]).question)
    if (first) return first
  }
  return asStr(input.mode) || previewInput(entry.input)
}

// --- ExitPlanMode: Claude presenting a plan to leave plan mode --------------
// Render the proposed plan as markdown, not a raw tool-input dump.
export function isPlanTool(name: string): boolean {
  return (name || '').toLowerCase() === 'exitplanmode'
}
export function planContent(input: unknown): string {
  return asStr(asObj(input).plan)
}

export function previewInput(input: unknown): string {
  if (input == null) return ''
  if (typeof input === 'string') return input
  if (typeof input === 'object') {
    const obj = input as Record<string, unknown>
    const preferred = ['file_path', 'path', 'command', 'pattern', 'query', 'url']
    for (const k of preferred) {
      if (typeof obj[k] === 'string') return obj[k] as string
    }
    const json = JSON.stringify(obj)
    return json.length > 80 ? json.slice(0, 80) + '…' : json
  }
  return String(input)
}

export function prettyInput(input: unknown): string {
  if (input == null) return ''
  if (typeof input === 'string') return input
  try {
    return JSON.stringify(input, null, 2)
  } catch {
    return String(input)
  }
}
