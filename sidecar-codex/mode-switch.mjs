// Permission mode → codex policy, and the switch of a live session to another
// mode between turns (AU-37).
//
// The thread gets its policy once, on thread/start / resume / fork. A later
// mode goes on the next `turn/start` as overrides that codex keeps "for this
// turn and subsequent turns" (app-server 0.154 schema):
//   - `approvalPolicy` of the new mode, always;
//   - `sandboxPolicy` only when the sandbox KIND changes. A workspace-write
//     object is built from `config/read`, so the user's network access and
//     writable roots from config.toml stay as they are (a bare `{ type }`
//     object would reset both); when config/read fails the switch is refused
//     rather than sent without them;
//   - `collaborationMode`: Plan turns run codex's built-in Plan collaboration
//     mode (its template is what makes the model write a `<proposed_plan>`,
//     which codex turns into a `plan` item); leaving Plan sends `default` once,
//     as the Plan template lasts "until a developer message explicitly ends
//     it" — within this sidecar, or on the first turn of a resumed thread the
//     broker says last ran in Plan (PUPPETEER_CODEX_RESUMED_FROM_PLAN). A
//     session that never ran in Plan never gets a collaboration mode, as it
//     "takes precedence over model, reasoning_effort, and developer
//     instructions". It carries the thread's own model and effort (the run's
//     pick, else what thread/start / resume reported).
//     `developer_instructions: null` keeps codex's own text of the mode;
//     Puppeteer's framing stays on the thread (`developerInstructions`).
// The mode in force changes only once codex took the turn; the broker is told
// with `_puppeteer_mode_changed`, also when a switch was refused (the chip goes
// back to the mode in force). A switch whose turn/start got no reply leaves it
// unknown until a turn/start carries the whole policy again.
import { additionalDirectoriesFrom, sandboxPolicyObject } from './codex-config.mjs'

export function policyFor(mode, { noTools = false, env = process.env } = {}) {
  // Tool-less: read-only sandbox, and every command outside codex's safe
  // allow-list asks — which emitPermission then declines. Env overrides are
  // ignored so a stray tuning knob can't loosen it.
  if (noTools) return { approvalPolicy: 'untrusted', sandbox: 'read-only' }
  let base
  switch (mode) {
    case 'plan':              base = { approvalPolicy: 'never',      sandbox: 'read-only' }; break
    // "Ask via UI" (default) must genuinely gate tool calls so a remote/desktop
    // `Deny` actually blocks execution. `on-request` lets Codex auto-run any
    // command it deems safe (and only asks to escalate), so a denied escalation
    // could still run in-sandbox — the P0 "Deny didn't block" bug. `untrusted`
    // asks for every command outside Codex's safe read-only allow-list, and a
    // `cancel`/`decline` on that prompt reliably prevents the command.
    case 'default':           base = { approvalPolicy: 'untrusted',  sandbox: 'workspace-write' }; break
    // Claude's `acceptEdits` has no one-to-one Codex policy. `on-request` with
    // workspace-write is the closest equivalent: edits inside the workspace are
    // sandboxed and allowed, while actions that need more access can still ask.
    // Codex 0.144+ rejects the old `on-failure` value during thread/start (seen
    // on 0.144; the v2 AskForApproval at openai/codex@d15bf1d has no such value);
    // `on-request` is in the 0.133.0-alpha.1 app-server schema and at d15bf1d.
    case 'acceptEdits':       base = { approvalPolicy: 'on-request', sandbox: 'workspace-write' }; break
    case 'bypassPermissions': base = { approvalPolicy: 'never',      sandbox: 'danger-full-access' }; break
    // Auto promises the engine decides and the user is not asked, as Claude's
    // auto does. `never` keeps the workspace sandbox as the limit: a command that
    // needs more fails back to Codex instead of asking the user.
    case 'auto':              base = { approvalPolicy: 'never',      sandbox: 'workspace-write' }; break
    // `dontAsk` / legacy: let Codex decide when to ask.
    default:                  base = { approvalPolicy: 'on-request', sandbox: 'workspace-write' }
  }
  // Explicit overrides (tuning knob / tests).
  if (env.PUPPETEER_CODEX_APPROVAL) base.approvalPolicy = env.PUPPETEER_CODEX_APPROVAL
  if (env.PUPPETEER_CODEX_SANDBOX) base.sandbox = env.PUPPETEER_CODEX_SANDBOX
  return base
}

// The app's modes; anything else on a `prompt` line is ignored (no switch).
export const MODES = new Set(['default', 'acceptEdits', 'plan', 'auto', 'bypassPermissions', 'dontAsk'])

/**
 * The turn/start `sandboxPolicy` of a workspace-write sandbox as the user's
 * config.toml sets it (`config/read`), plus the run's extra folders; null when
 * config/read fails.
 */
export async function workspaceWritePolicy({ env, cwd, request }) {
  const res = await request('config/read', { cwd }).catch((e) => ({ error: { message: e.message } }))
  if (!res || res.error) return null
  const w = res.result?.config?.sandbox_workspace_write ?? {}
  const user = Array.isArray(w.writable_roots) ? w.writable_roots.filter((d) => typeof d === 'string') : []
  return {
    type: 'workspaceWrite',
    writableRoots: [...new Set([...user, ...additionalDirectoriesFrom(env)])],
    networkAccess: w.network_access === true,
    excludeTmpdirEnvVar: w.exclude_tmpdir_env_var === true,
    excludeSlashTmp: w.exclude_slash_tmp === true,
  }
}

// A refused request's params (codex-0.133 wording, or a -32602).
const refused = (res) => !!res?.error && (res.error.code === -32602 || /unknown (field|variant)/i.test(res.error.message || ''))

/**
 * The live session's mode. `turnStart(params, mode, { model, effort, resent? })` sends
 * one turn/start with the switch to `mode` (when it differs from the mode in
 * force) and the collaboration mode, and returns codex's response.
 */
export function createModes({ initial, noTools, env, cwd, request, note, ctrl, resumedFromPlan }) {
  let current = initial
  // A turn/start that carried a switch got no reply (timeout, transport): codex
  // may still take it with that turn and keep it, so the mode it holds is unknown.
  let unsure = false
  // While unsure there is no mode in force to tell the broker.
  const told = () => { if (!unsure) ctrl('_puppeteer_mode_changed', { mode: current }) }
  let collabOff = noTools
  // A resumed thread that last ran in Plan still holds the Plan template.
  let endPlan = resumedFromPlan && initial !== 'plan'
  let warnedNoModel = false
  const policy = (mode) => policyFor(mode, { noTools, env })

  async function switchParams(target) {
    const from = policy(current)
    const to = policy(target)
    const p = { approvalPolicy: to.approvalPolicy }
    if (unsure || to.sandbox !== from.sandbox) {
      p.sandboxPolicy = to.sandbox === 'workspace-write'
        ? await workspaceWritePolicy({ env, cwd, request })
        : sandboxPolicyObject(to.sandbox)
      if (!p.sandboxPolicy) throw new Error('Codex config/read failed, and switching the sandbox without it would reset network access and writable roots')
    }
    return p
  }

  function collaboration(mode, leaving, { model, effort }) {
    const kind = mode === 'plan' ? 'plan' : leaving ? 'default' : null
    if (collabOff || !kind) return null
    if (!model) {
      if (kind === 'plan' && !warnedNoModel) note('⚠ Codex named no model for this thread, so Plan turns run without its plan collaboration mode; plan reviews may not appear.', 'warn')
      warnedNoModel = true
      return null
    }
    return { mode: kind, settings: { model, reasoning_effort: effort ?? null, developer_instructions: null } }
  }

  return {
    get current() { return unsure ? null : current },
    policy: () => policy(current),
    async turnStart(params, mode, opts = {}) {
      // A missing or unknown mode keeps the one in force (re-sent whole while unsure).
      const want = MODES.has(mode) ? mode : current
      const target = !noTools && (unsure || want !== current) ? want : null
      const next = target ?? current
      let sw = {}
      if (target) {
        try { sw = await switchParams(target) } catch (e) {
          told()
          return { error: { message: `permission mode not changed to ${target}: ${e.message}` } }
        }
      }
      const collab = collaboration(next, endPlan || (current === 'plan' && next !== 'plan'), opts)
      const send = (withCollab) => request('turn/start', { ...params, ...sw, ...(withCollab && collab ? { collaborationMode: collab } : {}) })
      let res
      try {
        res = await send(true)
        if (collab && refused(res)) {
          // A codex that does not take it (0.133–0.153 unverified): retry without,
          // and keep it off for the session once the retry went through.
          const retry = await send(false)
          if (!retry?.error) {
            collabOff = true
            if (collab.mode === 'plan') note(`⚠ This Codex does not take the plan collaboration mode (${res.error.message}); plan reviews may not appear.`, 'warn')
          }
          res = retry
        }
      } catch (e) {
        // A Plan switch may have set the Plan template too: end it on leaving.
        if (target) { unsure = true; if (target === 'plan') endPlan = true }
        throw e
      }
      if (res?.error) {
        // Not for a refusal turn-summary resends: the resend reports, so the chip does not flicker.
        if (target && !opts.resent?.(res)) told()
        return res
      }
      if (collab?.mode === 'default') endPlan = false
      if (target) {
        current = target
        unsure = false
        ctrl('_puppeteer_mode_changed', { mode: current })
      }
      return res
    },
  }
}
