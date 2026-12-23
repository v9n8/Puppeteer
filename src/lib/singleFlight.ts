/**
 * Calls made while `run` is still pending share its promise instead of starting
 * a second run; the next call after it settles starts a new one.
 */
export function singleFlight<T>(run: () => Promise<T>): () => Promise<T> {
  let inFlight: Promise<T> | null = null
  return () => {
    if (!inFlight) {
      inFlight = run().finally(() => {
        inFlight = null
      })
    }
    return inFlight
  }
}

/** Like `singleFlight`, per key: calls for a key whose run is pending share its promise. */
export function keyedSingleFlight<T>(): (key: string, run: () => Promise<T>) => Promise<T> {
  const inFlight = new Map<string, Promise<T>>()
  return (key, run) => {
    let pending = inFlight.get(key)
    if (!pending) {
      pending = run().finally(() => {
        inFlight.delete(key)
      })
      inFlight.set(key, pending)
    }
    return pending
  }
}
