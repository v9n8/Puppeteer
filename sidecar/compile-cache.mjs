// Node's compile cache keeps compiled code on disk, so the next start of a
// sidecar skips compiling its modules (and the Agent SDK) again. Node < 22.1
// has no enableCompileCache and simply runs as before.
//
// sidecar/, sidecar-codex/ and sidecar-mcp/lib/ hold the same copy of this
// file (sidecar/test-compile-cache.mjs checks it): each folder may be started
// on its own, so none imports another's.
import * as nodeModule from 'node:module'
import { homedir, tmpdir } from 'node:os'
import path from 'node:path'

// The release build's identifier, so the cache sits in its Tauri app cache dir.
// The dev build (identifier + .dev) shares that folder: entries are keyed by
// file path and content, so the two never mix up.
const APP_ID = 'io.github.v9n8.puppeteer'

/**
 * The user's own cache folder for `platform`: macOS ~/Library/Caches,
 * Windows %LOCALAPPDATA%, Linux $XDG_CACHE_HOME else ~/.cache. Never Node's
 * default os.tmpdir() on Linux: that is the /tmp every user shares, where
 * another user could create the folder first. On macOS and Windows the temp
 * dir is per user, so it is the fallback there. null: no safe folder.
 */
export function cacheDirFor(platform, env, home, tmp) {
  const p = platform === 'win32' ? path.win32 : path.posix
  const abs = (dir) => (dir && p.isAbsolute(dir) ? dir : null)
  const under = (dir) => p.join(dir, APP_ID, 'node-compile-cache')
  if (platform === 'win32') {
    const base = abs(env.LOCALAPPDATA) ?? abs(tmp)
    return base && under(base)
  }
  if (platform === 'darwin') {
    const base = abs(home) ? p.join(home, 'Library', 'Caches') : abs(tmp)
    return base && under(base)
  }
  const base = abs(env.XDG_CACHE_HOME) ?? (abs(home) && p.join(home, '.cache'))
  return base && under(base)
}

/**
 * Turn the cache on in `dir` (default: cacheDirFor this process). Returns
 * Node's result, or null when this Node has no cache, there is no safe folder
 * or it threw. Never throws and never writes stdout, which carries the
 * protocol: a cache that cannot open only costs the speed-up, so it is
 * reported on `warn`.
 */
export function startCompileCache(mod = nodeModule, warn = (m) => console.error(m), dir) {
  if (typeof mod.enableCompileCache !== 'function') return null
  try {
    const target = dir === undefined ? cacheDirFor(process.platform, process.env, homedir(), tmpdir()) : dir
    if (!target) return null
    const result = mod.enableCompileCache(target)
    if (result?.status === mod.constants?.compileCacheStatus?.FAILED) warn(`compile cache off: ${result.message}`)
    return result
  } catch (e) {
    warn(`compile cache off: ${e instanceof Error ? e.message : e}`)
    return null
  }
}
