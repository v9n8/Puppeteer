// Which sidecar process of a run the webview is following. One run can have
// several processes over its life (a start, then one per resume); each one's
// `run:activated` and `run:done` carry its generation, which grows with every
// spawn. An older process' `run:done` arriving after the next one activated
// must not tear the running session down.

function isGeneration(g: unknown): g is number {
  return typeof g === 'number' && Number.isSafeInteger(g) && g >= 0
}

/** Remember the highest generation `run:activated` announced for a run (non-numbers ignored). */
export function noteActivated(seen: Map<string, number>, runId: string, generation: unknown): void {
  if (!isGeneration(generation)) return
  const prev = seen.get(runId)
  if (prev === undefined || generation > prev) seen.set(runId, generation)
}

/**
 * A `run:done` from a session older than the one last activated: ignore it
 * entirely. False when it carries no generation or no activation was seen
 * (applied as before).
 */
export function isStaleDone(seen: Map<string, number>, runId: string, generation: unknown): boolean {
  if (!isGeneration(generation)) return false
  const latest = seen.get(runId)
  return latest !== undefined && generation < latest
}
