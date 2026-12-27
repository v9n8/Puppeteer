// Puppeteer relay client (AU-07): run a tool through the broker's `op:"exec"`.
//
// The app spawns the real tool with the credential in that child's env only;
// this side never sees a secret. Over the broker socket (a named pipe on
// Windows) it sends one JSON request line, reads one JSON decision line, and
// after `allow` both sides switch to binary frames:
//   type:u8 | len:u32 BE | payload (at most 64 KiB)
//   0x01 stdin data, 0x02 stdin EOF, 0x03 signal (INT / TERM / HUP)   client → app
//   0x11 stdout, 0x12 stderr, 0x13 exit JSON, 0x14 spawn failure       app → client
// An idle app sends an empty stdout frame every second (its disconnect check).
// Nothing is sent before the decision. Closing the connection early makes the
// app kill the child's whole tree, so the write side stays open until the end.

import net from 'node:net'
import { constants } from 'node:os'

export const FRAME = Object.freeze({
  STDIN: 0x01,
  STDIN_EOF: 0x02,
  SIGNAL: 0x03,
  STDOUT: 0x11,
  STDERR: 0x12,
  EXIT: 0x13,
  SPAWN_FAILED: 0x14,
})
export const MAX_PAYLOAD = 64 * 1024
const APP_FRAMES = new Set([FRAME.STDOUT, FRAME.STDERR, FRAME.EXIT, FRAME.SPAWN_FAILED])
const SIGNALS = { SIGINT: 'INT', SIGTERM: 'TERM', SIGHUP: 'HUP' }

/**
 * The exit code a shell reports for a tool a signal killed: 128 + n. `signal` is a
 * name (`SIGTERM`) or the app's `SIG<n>` for one it has no name for
 * (broker/exec/mod.rs `exit_parts`). 1 for a name with no number here; null for none.
 * @param {string|null|undefined} signal
 * @returns {number|null}
 */
export function signalExitCode(signal) {
  if (!signal) return null
  const n = /^SIG(\d+)$/.exec(signal)?.[1]
  const num = n ? Number(n) : constants.signals[signal]
  return num ? 128 + num : 1
}

/**
 * One frame on the wire. `payload` must be at most MAX_PAYLOAD bytes.
 * @param {number} type
 * @param {Buffer|string} [payload]
 */
export function encodeFrame(type, payload = Buffer.alloc(0)) {
  const body = Buffer.isBuffer(payload) ? payload : Buffer.from(payload)
  const head = Buffer.alloc(5)
  head[0] = type
  head.writeUInt32BE(body.length, 1)
  return Buffer.concat([head, body])
}

/** Frames of `type` for `data`, cut at MAX_PAYLOAD. */
export function encodeData(type, data) {
  const out = []
  for (let i = 0; i < data.length; i += MAX_PAYLOAD) out.push(encodeFrame(type, data.subarray(i, i + MAX_PAYLOAD)))
  return out
}

/** Incremental decoder of the app's frames. `push` throws on a bad frame. */
export class FrameDecoder {
  constructor() {
    this.buf = Buffer.alloc(0)
  }

  /** @param {Buffer} chunk @returns {{type: number, payload: Buffer}[]} */
  push(chunk) {
    this.buf = this.buf.length ? Buffer.concat([this.buf, chunk]) : chunk
    const out = []
    while (this.buf.length >= 1) {
      const type = this.buf[0]
      if (!APP_FRAMES.has(type)) throw new Error(`unknown relay frame 0x${type.toString(16)}`)
      if (this.buf.length < 5) break
      const len = this.buf.readUInt32BE(1)
      if (len > MAX_PAYLOAD) throw new Error('relay frame too long')
      if (this.buf.length < 5 + len) break
      out.push({ type, payload: this.buf.subarray(5, 5 + len) })
      this.buf = this.buf.subarray(5 + len)
    }
    return out
  }
}

/**
 * Run `req` (an `op:"exec"` request) through the broker at `sockPath`.
 * Resolves with the decision line, plus `exit` ({code, signal}) or `failure`
 * (`not_found` / `batch_refused` / `exec_failed`) after an `allow`. Rejects
 * when the broker cannot be reached or closes before the end.
 * @param {string} sockPath
 * @param {object} req
 * @param {{stdin?: import('node:stream').Readable|null, stdout?: import('node:stream').Writable, stderr?: import('node:stream').Writable, onDecision?: (d: object) => void, onStderr?: (chunk: Buffer) => void, signals?: NodeJS.EventEmitter|null}} [io]
 */
export function exec(sockPath, req, io = {}) {
  const stdin = io.stdin === undefined ? process.stdin : io.stdin
  const stdout = io.stdout ?? process.stdout
  const stderr = io.stderr ?? process.stderr
  const signals = io.signals === undefined ? process : io.signals
  return new Promise((resolve, reject) => {
    const conn = net.createConnection(sockPath)
    let decision = null
    let head = Buffer.alloc(0)
    const decoder = new FrameDecoder()
    let settled = false
    const handlers = []
    // The streams a `drain` listener already waits on: frames that arrive in the
    // same chunk after a full write must not add one listener each.
    const waitingDrain = new Set()

    const done = (fn, arg) => {
      if (settled) return
      settled = true
      for (const [sig, h] of handlers) signals.off(sig, h)
      if (stdin) {
        stdin.off('data', onStdin)
        stdin.off('end', onStdinEnd)
        stdin.pause()
      }
      conn.destroy()
      fn(arg)
    }
    const send = (buf) => conn.write(buf)

    const onStdin = (chunk) => {
      let ok = true
      for (const f of encodeData(FRAME.STDIN, Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk))) ok = send(f) && ok
      if (!ok) {
        stdin.pause()
        conn.once('drain', () => stdin.resume())
      }
    }
    const onStdinEnd = () => send(encodeFrame(FRAME.STDIN_EOF))

    const startRelay = () => {
      if (stdin) {
        stdin.on('data', onStdin)
        stdin.on('end', onStdinEnd)
        stdin.resume()
      } else {
        onStdinEnd()
      }
      if (signals) {
        for (const [sig, name] of Object.entries(SIGNALS)) {
          const h = () => send(encodeFrame(FRAME.SIGNAL, name))
          handlers.push([sig, h])
          try {
            signals.on(sig, h)
          } catch {
            // A signal this platform cannot listen for.
          }
        }
      }
    }

    const onFrames = (frames) => {
      for (const f of frames) {
        if (f.type === FRAME.STDOUT || f.type === FRAME.STDERR) {
          const out = f.type === FRAME.STDOUT ? stdout : stderr
          if (f.type === FRAME.STDERR && io.onStderr) io.onStderr(f.payload)
          if (!out.write(f.payload) && !waitingDrain.has(out)) {
            waitingDrain.add(out)
            conn.pause()
            out.once('drain', () => {
              waitingDrain.delete(out)
              // The other stream may still be full: resuming now would buffer
              // its frames past its high-water mark.
              if (waitingDrain.size === 0) conn.resume()
            })
          }
        } else if (f.type === FRAME.EXIT) {
          let exit
          try {
            exit = JSON.parse(f.payload.toString('utf8'))
          } catch {
            exit = { code: null, signal: null }
          }
          return done(resolve, { ...decision, exit })
        } else {
          return done(resolve, { ...decision, failure: f.payload.toString('utf8') })
        }
      }
    }

    conn.on('connect', () => send(JSON.stringify(req) + '\n'))
    conn.on('data', (chunk) => {
      if (settled) return
      try {
        if (decision) return onFrames(decoder.push(chunk))
        head = Buffer.concat([head, chunk])
        const nl = head.indexOf(0x0a)
        if (nl < 0) return
        decision = JSON.parse(head.subarray(0, nl).toString('utf8'))
        io.onDecision?.(decision)
        if (decision.decision !== 'allow') return done(resolve, decision)
        startRelay()
        const rest = head.subarray(nl + 1)
        if (rest.length) onFrames(decoder.push(rest))
      } catch (e) {
        done(reject, e)
      }
    })
    conn.on('error', (e) => done(reject, e))
    conn.on('close', () => done(reject, new Error('broker closed connection')))
  })
}
