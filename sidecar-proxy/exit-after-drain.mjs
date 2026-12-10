// Exit a relay client only after its stdout / stderr flushed (F-09).
//
// On macOS a write to a pipe is asynchronous: what Node still queues when
// `process.exit()` runs is dropped, so a slow reader lost the tail of a
// relayed output while the exit code still reported success.

/**
 * Exit with `code` once every stream has written what it still holds.
 * @param {number} code
 * @param {{streams?: import('node:stream').Writable[], exit?: (code: number) => void}} [opts]
 */
export function exitAfterDrain(code, { streams = [process.stdout, process.stderr], exit = (c) => process.exit(c) } = {}) {
  let pending = streams.length
  if (pending === 0) return exit(code)
  const one = () => {
    if (--pending === 0) exit(code)
  }
  for (const s of streams) {
    // Reader gone (EPIPE): nothing more can be delivered; still exit with `code`.
    s.on('error', () => {})
    // An empty write calls back once every earlier write completed, or with the
    // error (e.g. ERR_STREAM_DESTROYED) that ends the wait. Waiting for 'drain'
    // would miss a small pending write: it fires only after write() returned false.
    if (s.writableLength === 0) one()
    else s.write('', one)
  }
}
