// What a Codex session takes from the broker's env beyond the permission mode:
// the auto-compact ceiling (a `-c` override fixed before the app-server
// starts) and the run's extra folders (writable roots on the thread, merged with
// the user's own). Unset or invalid, both leave the argv and every request as
// they were.
import { isAbsolute } from 'node:path'

// The auto-compact ceiling (runs::compact_window, as for Claude): "400k", "1M",
// "250000", the backend's sizes. k = 1,000, m = 1,000,000. Codex caps the value
// at 90 % of the model's window, but never raises a low one: a ceiling of a few
// thousand tokens would compact on every request, so one below the floor is
// skipped (Claude Code clamps it to its own bound). Only a whole number reaches
// codex: a bad value of model_auto_compact_token_limit stops the app-server at start.
export const COMPACT_LIMIT_ENV = 'PUPPETEER_CODEX_COMPACT_LIMIT'
export const MIN_COMPACT_LIMIT = 100_000

/** The `-c` override for the ceiling in `env`, or `[]` (unset, tool-less, or not a size / below the floor, then with a warn line). */
export function compactLimitArgs(env, noTools, note) {
  const raw = env[COMPACT_LIMIT_ENV]
  if (noTools || !raw) return []
  const m = /^([1-9]\d*)([kKmM]?)$/.exec(raw)
  const tokens = m ? Number(m[1]) * ({ k: 1e3, m: 1e6 }[m[2].toLowerCase()] ?? 1) : NaN
  if (!Number.isSafeInteger(tokens)) {
    note(`⚠ Auto-compact limit ${JSON.stringify(raw.slice(0, 32))} is not a size such as 400k; Codex uses its own limit.`, 'warn')
    return []
  }
  if (tokens < MIN_COMPACT_LIMIT) {
    note(`⚠ Auto-compact limit ${raw} is below 100k, so Codex would compact on almost every request; Codex uses its own limit.`, 'warn')
    return []
  }
  return ['-c', `model_auto_compact_token_limit=${tokens}`]
}

// Folders outside the cwd the run needs (its own folder, an input's task
// folder), from the broker's PUPPETEER_ADDITIONAL_DIRS: a JSON array of absolute
// paths (src-tauri/src/data_root/run_env.rs). Same rule as the Claude sidecar's
// sidecar/run-dirs.mjs (test-verify-round.mjs compares the two); a copy, as each
// sidecar may be started from a path of its own.
export const ADDITIONAL_DIRS_ENV = 'PUPPETEER_ADDITIONAL_DIRS'

/** The folders in `env`, or `[]` when the variable is unset or not an array of absolute paths. */
export function additionalDirectoriesFrom(env) {
  const raw = env[ADDITIONAL_DIRS_ENV]
  if (!raw) return []
  let dirs
  try {
    dirs = JSON.parse(raw)
  } catch (e) {
    console.error(`${ADDITIONAL_DIRS_ENV} is not JSON, ignored: ${e.message}`)
    return []
  }
  if (!Array.isArray(dirs) || !dirs.every((d) => typeof d === 'string' && isAbsolute(d))) {
    console.error(`${ADDITIONAL_DIRS_ENV} is not an array of absolute paths, ignored`)
    return []
  }
  return dirs
}

// The writable roots to ask for: none unless the sandbox is workspace-write
// (read-only already reads outside the cwd, full access needs nothing), the
// session has tools and the env names folders. Then the user's effective roots
// (config/read) plus the folders, without duplicates: a thread's override
// replaces the user's list, so it must carry it. When config/read fails the
// folders are left out (a warn line) rather than sent alone, which would drop
// the user's roots.
export async function writableRoots(sandbox, { env, noTools, cwd, request, note }) {
  const dirs = noTools || sandbox !== 'workspace-write' ? [] : additionalDirectoriesFrom(env)
  if (!dirs.length) return []
  const res = await request('config/read', { cwd }).catch((e) => ({ error: { message: e.message } }))
  if (!res || res.error) {
    note(`⚠ Codex config/read failed (${res?.error?.message || 'no reply'}); the run's extra folders were not added to its sandbox.`, 'warn')
    return []
  }
  const user = res.result?.config?.sandbox_workspace_write?.writable_roots
  return [...new Set([...(Array.isArray(user) ? user.filter((d) => typeof d === 'string') : []), ...dirs])]
}

/** The thread start / resume / fork param that carries `roots`, or nothing. */
export const rootsConfig = (roots) => (roots.length ? { config: { sandbox_workspace_write: { writable_roots: roots } } } : {})

// Map the thread/start `sandbox` string onto the turn/start `sandboxPolicy`
// object shape, used only when the policy goes on every turn (index.mjs
// policyOnEveryTurn). Only `type` is set, plus the writable roots when there
// are any, so the other fields take the app-server defaults (no network).
export function sandboxPolicyObject(sandbox, roots = []) {
  switch (sandbox) {
    case 'read-only':          return { type: 'readOnly' }
    case 'danger-full-access': return { type: 'dangerFullAccess' }
    case 'workspace-write':
    default:                   return roots.length ? { type: 'workspaceWrite', writableRoots: roots } : { type: 'workspaceWrite' }
  }
}
