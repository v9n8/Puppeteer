// One connection test (or host-key trust, which ends in a test) per server at
// a time on the Servers screen, so a server's spinner follows the ssh that is
// really running and a server never gets two at once.
//
// Free of Vue / Tauri / `@/` imports so `node --test` can load it.

interface Running<R> {
  /** The server's save counter when the test started. */
  seq: number | undefined
  done: Promise<R>
}

export interface ServerTestLock<R> {
  /**
   * Runs `start` for server `id` once nothing else runs for it. A caller with
   * `share` gets the running test's outcome when that test is about the current
   * settings; a test started before a save (another target), or a caller that
   * must not share (a trust the user confirmed), waits for it to end and then
   * runs its own. Settles like `start` (and also when the waited-on run rejects).
   */
  run(id: string, start: () => Promise<R>, share: boolean): Promise<R>
}

/** `currentSeq` reads the server's save counter: a save bumps it. */
export function createServerTestLock<R>(currentSeq: (id: string) => number | undefined): ServerTestLock<R> {
  const running = new Map<string, Running<R>>()

  function run(id: string, start: () => Promise<R>, share: boolean): Promise<R> {
    const current = running.get(id)
    if (current) {
      if (share && current.seq === currentSeq(id)) return current.done
      const again = () => run(id, start, share)
      return current.done.then(again, again)
    }
    const entry: Running<R> = { seq: currentSeq(id), done: start() }
    // Cleared before anyone waiting on it retries, so the first retry starts the next run.
    entry.done = entry.done.finally(() => {
      if (running.get(id) === entry) running.delete(id)
    })
    running.set(id, entry)
    return entry.done
  }

  return { run }
}
