// Where a file a run log points at lives on disk (CA-24: tool-result images in
// `<runs>/<run_id>/images/`). Kept free of Vue / DOM / `@/` imports so it can be
// unit-tested with `node --test`.

// The only names the app writes: 8 bytes of SHA-256 in hex + a raster type.
// Anything else in a log line is refused, so a line can never make the app
// load an arbitrary file through the asset protocol.
const IMAGE_REF_RE = /^images\/[0-9a-f]{16}\.(png|jpg|gif|webp)$/

/**
 * The absolute path of `rel` (a ref from a line of `logPath`), or null when the
 * ref is not one the app writes or the log is not `<runs>/<runId>.log` (a
 * mirrored transcript has no run folder).
 */
export function assetPath(logPath: string, runId: string, rel: string): string | null {
  if (!runId || !IMAGE_REF_RE.test(rel)) return null
  const sep = logPath.includes('\\') && !logPath.includes('/') ? '\\' : '/'
  const tail = `${sep}${runId}.log`
  if (!logPath.endsWith(tail)) return null
  const dir = logPath.slice(0, -tail.length)
  return [dir, runId, ...rel.split('/')].join(sep)
}

/** True inside the desktop app's webview: a local file can be shown. Not on the phone. */
export function canShowLocalFiles(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

const logPaths = new Map<string, Promise<string | null>>()

/**
 * The run's log path from `fetch`, asked once per run while it is a run log.
 * A miss (no log yet, a mirrored transcript) or a failure is not kept, so the
 * next image asks again once the log exists.
 */
export function cachedLogPath(runId: string, fetch: (runId: string) => Promise<string | null>): Promise<string | null> {
  let p = logPaths.get(runId)
  if (!p) {
    p = fetch(runId)
    logPaths.set(runId, p)
    p.then(
      (path) => {
        if (!path || !path.endsWith(`${runId}.log`)) logPaths.delete(runId)
      },
      () => logPaths.delete(runId),
    )
  }
  return p
}
