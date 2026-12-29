// Options main.mjs (startQuery) puts on a Claude session beyond the caller's: the
// OS secret store deny rules, the wake tools a side chat loses, the text-only
// lockdown of a side task, the verify before done `Stop` hook and the AGENTS.md
// fallback switch. They read no session state and send nothing to the broker.
import { readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { CHECK_COMMANDS, VERIFY_REASON, WRITE_COMMANDS } from './verify-patterns.mjs'

const NO_TOOLS_REASON = 'This session has no tool access.'
// System prompt of a tool-less side task; each task's own instructions come in
// the user message.
const SIDE_TASK_SYSTEM_PROMPT = "You are a text-processing engine inside the Puppeteer app. Follow the user's instruction exactly and return only the requested output."

// Agents never read the OS secret store where Puppeteer keeps PATs / tokens (and the
// sealed secret notes vault): the macOS Keychain, the Linux Secret Service / KWallet,
// the Windows Credential Manager. Deny rules hold in every permission mode, bypass
// included. Every OS gets every rule: a rule for another OS never fires, and WSL can
// still reach the Windows store (`cmdkey.exe`, `powershell.exe`).
// This is a deny list, not a security boundary: a determined agent goes around it
// (another binary or path, a script, other casing — Bash rules are case-sensitive),
// which is why secret notes are also encrypted under a password only the user knows.
const SECRET_SERVICE_BUSES = ['org.freedesktop.secrets', 'org.kde.kwalletd']
export const KEYCHAIN_DENY_RULES = [
  'Bash(security find-generic-password:*)',
  'Bash(security find-internet-password:*)',
  'Bash(security dump-keychain:*)',
  'Bash(security export:*)',
  // Linux: the store's own CLIs (they do nothing else), and D-Bus clients that
  // name the store's service.
  ...['secret-tool', 'kwallet-query', 'kwalletcli'].map((cli) => `Bash(${cli}:*)`),
  ...['gdbus', 'busctl', 'dbus-send', 'qdbus'].flatMap((cli) =>
    SECRET_SERVICE_BUSES.map((bus) => `Bash(${cli} *${bus}*)`)),
  // Windows, from Git Bash / WSL and from the PowerShell tool (whose rules match
  // case-insensitively, with or without `.exe`).
  ...['cmdkey', 'cmdkey.exe', 'vaultcmd', 'vaultcmd.exe'].map((cli) => `Bash(${cli}:*)`),
  ...['cmdkey', 'vaultcmd'].map((cli) => `PowerShell(${cli}:*)`),
  ...['Get-StoredCredential', 'CredRead', 'CredEnumerate', 'PasswordVault'].flatMap((api) =>
    [`Bash(*${api}*)`, `PowerShell(*${api}*)`]),
]

// Tools that wake a session after its turn ends. CLAUDE_CODE_DISABLE_BACKGROUND_TASKS
// (set by Puppeteer for a side chat only) blocks backgrounded Bash and Agent, but not
// these: Monitor still starts a background task, ScheduleWakeup and the Cron tools
// fire a new turn later. CronDelete / CronList are useless without CronCreate.
export const WAKE_TOOLS = ['Monitor', 'ScheduleWakeup', 'CronCreate', 'CronDelete', 'CronList']

// A session's deny list: the secret store rules always, plus the wake tools when
// background tasks are off. The value is read once per process, so a parked
// process keeps its list; the var is in the warm reuse key on the Rust side.
export function disallowedToolsFor(env) {
  return env.CLAUDE_CODE_DISABLE_BACKGROUND_TASKS === '1' ? [...KEYCHAIN_DENY_RULES, ...WAKE_TOOLS] : KEYCHAIN_DENY_RULES
}

// Lock a session's options down to text-only: no built-in tools, no MCP servers
// (passed or from settings/plugins), no skills, and any tool call that still
// reaches the permission layer is denied — never auto-approved. Used for the
// translation engine, whose prompts carry UNTRUSTED text (Slack messages, GitHub
// comments) that could otherwise prompt-inject a Bash/Write/WebFetch call.
// It also loads no user/project settings, hooks or CLAUDE.md and runs on a short
// prompt of its own: none of that belongs in a one-off translation (AC-12).
// Overrides whatever the caller or env fallbacks set.
export function applyNoTools(options) {
  options.settingSources = []
  options.systemPrompt = { type: 'custom', prompt: SIDE_TASK_SYSTEM_PROMPT }
  options.tools = []
  options.allowedTools = []
  options.mcpServers = {}
  options.strictMcpConfig = true
  options.skills = []
  // 'dontAsk' denies anything not pre-approved instead of prompting; the
  // callback is a second wall in case a call still asks.
  options.permissionMode = 'dontAsk'
  options.canUseTool = async () => ({ behavior: 'deny', message: NO_TOOLS_REASON })
  delete options.allowDangerouslySkipPermissions
  return options
}

// Verify before done (AC-24): a worker's or unattended turn (always), or a watched
// one that opted in (UX-105), should not end on "done" after changing files with
// no check run. The `Stop` hook sends the agent back
// once per turn with VERIFY_REASON when the turn changed files (an edit tool, or
// a Bash command that writes) and ran no check. Puppeteer's own internal hook,
// not a user-editable one. The tools come from the tool hooks, not from the
// message loop: the SDK runs a hook as soon as the CLI asks, possibly before the
// loop has read the messages that came before it.
const EDIT_TOOLS = ['Edit', 'Write', 'MultiEdit', 'NotebookEdit']
export function verifyOnStopHooks() {
  const turn = { edited: false, checked: false, blocked: false }
  // A failed edit changed nothing; a failed check (red tests) still ran.
  const track = async (input) => {
    const ran = input.hook_event_name === 'PostToolUse'
    if (EDIT_TOOLS.includes(input.tool_name)) {
      if (ran) turn.edited = true
    } else if (input.tool_name === 'Bash') {
      const command = String(input.tool_input?.command ?? '')
      if (CHECK_COMMANDS.some((re) => re.test(command))) turn.checked = true
      if (ran && WRITE_COMMANDS.some((re) => re.test(command))) turn.edited = true
    }
    return {}
  }
  // Blocks once per turn: `stop_hook_active` is set on the stop that follows a
  // block, and `blocked` holds even if it were not.
  const stop = async (input) => {
    if (turn.edited && !turn.checked && !turn.blocked && !input.stop_hook_active) {
      turn.blocked = true
      return { decision: 'block', reason: VERIFY_REASON }
    }
    // The turn ends: the next one starts clean.
    turn.edited = turn.checked = turn.blocked = false
    return {}
  }
  // Every event key holds a matcher list: one undefined event drops every hook
  // (fixed in SDK 0.3.321).
  const tools = [{ matcher: [...EDIT_TOOLS, 'Bash'].join('|'), hooks: [track] }]
  return { PostToolUse: tools, PostToolUseFailure: tools, Stop: [{ hooks: [stop] }] }
}

// Claude Code reads AGENTS.md (Codex's file) when a project has no CLAUDE.md. Where every
// AGENTS.md from cwd up to the root holds nothing but Puppeteer-written blocks, those only duplicate
// the rules Claude already gets from .claude/rules — so turn the fallback off for that session.
// The switch drops ALL AGENTS.md files, so any hand-written content keeps it on (the Puppeteer app
// warns about the duplication instead).
const PUPPETEER_BLOCK = /<!-- puppeteer:([\w-]+):([\w-]+) START -->[\s\S]*?<!-- puppeteer:\1:\2 END -->/g
export function puppeteerManagesAgentsMd(cwd) {
  let dir = resolve(cwd || process.cwd())
  let sawPuppeteerBlocks = false
  for (;;) {
    let text = null
    try {
      text = readFileSync(join(dir, 'AGENTS.md'), 'utf8')
    } catch { /* no AGENTS.md here */ }
    if (text !== null) {
      const rest = text.replace(PUPPETEER_BLOCK, '')
      if (rest.trim() !== '') return false
      if (rest !== text) sawPuppeteerBlocks = true
    }
    const parent = dirname(dir)
    if (parent === dir) return sawPuppeteerBlocks
    dir = parent
  }
}
export function claudeMdOnly(options) {
  options.settings = {
    ...options.settings,
    pluginConfigs: { 'agents-md@builtin': { options: { instructionFiles: 'claude-md' } } },
  }
}
