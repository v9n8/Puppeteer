// Model, effort and permission mode of a live Claude session (TR-14). A process
// the app keeps warm between turns takes the next message's settings in place
// through the SDK's own setters. What the SDK cannot switch on a running CLI
// (thinking on or off, into or out of bypassPermissions) and an effort the
// target model does not take are refused before any SDK call; the app then
// closes this process and spawns one with the new settings, so no turn ever
// runs on the old ones.
//
//   stdin  { "type": "reconfigure", model?, effort?, permissionMode? }   only what changed
//   stdout { "type": "_puppeteer_reconfigured", model?, effort?, permissionMode? }
//          { "type": "_puppeteer_reconfigure_refused", reason }
//
// A model switch makes the CLI echo one replayed `user` line of its own
// (`<local-command-stdout>Set model to …`), during the switch or just after
// its reply. A new process never shows it, and the app would take it for a
// turn of the parked process (and log it as a message), so `switchEcho` keeps
// that one line here. Any other line still goes out.

import { canonicalClaudeModel, claudeEffortLevels } from './effort-levels.mjs'
import { supportsAdaptiveThinking } from './thinking-options.mjs'

// What the session runs with. `effort` is the level the run asked for (before
// the model filter), `appliedEffort` the one the CLI got.
const live = { model: undefined, fallbackModel: undefined, effort: undefined, appliedEffort: undefined, permissionMode: undefined, thinking: false }

// The options the session was started with, and the effort it asked for.
export function noteSession(options, effort) {
  live.model = options.model
  live.fallbackModel = options.fallbackModel
  live.effort = effort || undefined
  live.appliedEffort = options.effort
  live.permissionMode = options.permissionMode
  live.thinking = Boolean(options.thinking)
}

// Read at call time: the routing ceiling, canUseTool and elicitations follow a switch.
export const liveModel = () => live.model
export const liveMode = () => live.permissionMode

const BYPASS = 'bypassPermissions'
// applyThinking's rule: on only when the model and the fallback both take it.
const thinkingOn = (model) => [model, live.fallbackModel].every((m) => supportsAdaptiveThinking(canonicalClaudeModel(m)))

// The setter calls `cmd` needs (undefined: no call), or why a new process must take it.
export function planReconfigure(cmd) {
  const given = (k) => typeof cmd[k] === 'string' && cmd[k] !== ''
  // Spawned on the fallback model, the session has none; a new process on
  // another model would get it (index.mjs), and a live CLI cannot take one.
  const envFallback = process.env.PUPPETEER_FALLBACK_MODEL
  if (given('model') && !live.fallbackModel && envFallback && cmd.model !== envFallback) {
    return { refused: 'the fallback model needs a new process' }
  }
  const target = given('model') ? cmd.model : live.model
  const levels = claudeEffortLevels(target)
  const name = target || 'the default model'
  if (given('effort') && !levels.includes(cmd.effort)) return { refused: `effort ${cmd.effort} is not available on ${name}` }
  const asked = given('effort') ? cmd.effort : live.effort
  // The spawn's filter (index.mjs): a level the model cannot take is left out.
  const effort = asked && levels.includes(asked) ? asked : undefined
  if (live.appliedEffort && !effort) return { refused: `effort ${live.appliedEffort} is not available on ${name}` }
  // A new process leaves the fallback out when it equals the model.
  if (given('model') && cmd.model === live.fallbackModel) return { refused: 'the model is the fallback model' }
  if (thinkingOn(target) !== live.thinking) return { refused: `thinking would turn ${live.thinking ? 'off' : 'on'}` }
  if (given('permissionMode') && (cmd.permissionMode === BYPASS) !== (live.permissionMode === BYPASS)) {
    return { refused: 'bypassPermissions needs a new process' }
  }
  return {
    asked,
    model: given('model') && cmd.model !== live.model ? cmd.model : undefined,
    effort: effort !== live.appliedEffort ? effort : undefined,
    permissionMode: given('permissionMode') && cmd.permissionMode !== live.permissionMode ? cmd.permissionMode : undefined,
  }
}

// `q`: the live query. In order model → effort → mode; a setter that throws
// refuses the whole change (a part already applied does not matter: the app
// closes this process).
export async function reconfigure(cmd, q, send) {
  const refuse = (reason) => send({ type: '_puppeteer_reconfigure_refused', reason })
  if (!q) return refuse('no live session')
  const steps = planReconfigure(cmd)
  if (steps.refused) return refuse(steps.refused)
  const done = {}
  try {
    if (steps.model !== undefined) {
      Object.assign(echo, { due: true, until: Infinity })
      await q.setModel(steps.model)
      live.model = done.model = steps.model
    }
    if (steps.effort !== undefined) {
      await q.applyFlagSettings({ effortLevel: steps.effort })
      live.appliedEffort = done.effort = steps.effort
    }
    if (steps.permissionMode !== undefined) {
      await q.setPermissionMode(steps.permissionMode)
      live.permissionMode = done.permissionMode = steps.permissionMode
    }
  } catch (e) {
    return refuse(String(e?.message ?? e))
  } finally {
    if (steps.model !== undefined) echo.until = Date.now() + ECHO_GRACE_MS
  }
  live.effort = steps.asked
  send({ type: '_puppeteer_reconfigured', ...done })
}

// How long after a model switch's reply its echo may still come.
const ECHO_GRACE_MS = 3000
// The last model switch's echo: still to come, and until when.
const echo = { due: false, until: 0 }

// True for the one line a model switch echoes; the caller drops it.
export function switchEcho(message) {
  if (!echo.due || Date.now() > echo.until) return false
  const content = message?.message?.content
  const isEcho = message?.type === 'user' && message.isReplay === true && message.parent_tool_use_id == null &&
    typeof content === 'string' && content.startsWith('<local-command-stdout>')
  if (isEcho) echo.due = false
  return isEcho
}
