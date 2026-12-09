/**
 * Latest-call-wins guard for overlapping async work: call `begin()` at the start
 * of each run; after an `await`, apply the result only while the returned
 * function says this run is still the newest.
 */
export function latestOnly(): () => () => boolean {
  let latest = 0
  return () => {
    const mine = ++latest
    return () => mine === latest
  }
}
