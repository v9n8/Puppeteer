// Folders outside the cwd a session may read without a prompt (the SDK's
// `additionalDirectories`), from the broker's PUPPETEER_ADDITIONAL_DIRS: a JSON
// array of absolute paths (src-tauri/src/data_root/run_env.rs). Puppeteer sets it
// only when the app keeps its data in the home root (`~/.puppeteer*`): the run's
// own folder lies outside the project there. Unset: none, as before.
import { isAbsolute } from 'node:path'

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
