// Fixture stand-in for `src/controller/connection.ts` (the relay WebSocket +
// E2E session). It replaces only the transport: every decrypted frame still goes
// through the real `parseStreamPayload`, then to the real `onStream` handler
// (the Controller's `createRunStore().apply`, or the remote-desktop IPC client
// built on the real `IpcCore`). Commands the app sends land on `host`, set by
// the test, which answers with wire JSON.
import { ref } from 'vue'
import { openRunCmd, closeRunCmd, parseStreamPayload } from '@/controller/protocol'

/** Every connection the app created, oldest first. */
export const connections = []
/** The fixture host: `{ onConnect(conn), onCommand(conn, cmd) }`. */
export const host = { current: null }

export class ControllerConnection {
  constructor(link, secret, onStream, opts = {}) {
    this.link = link
    this.secret = secret
    this.onStream = onStream
    this.opts = opts
    this.sent = []
    this.closed = false
    this.state = {
      status: ref('idle'), roomId: ref(null), hostFingerprint: ref(null), lastError: ref(null), live: ref(false),
      decodeErrors: ref(0), auth: ref(null), superseded: ref(false), hostFeatures: ref(null), authEpoch: ref(0),
      streamGaps: ref(0),
    }
    connections.push(this)
  }

  get isActive() {
    return this.state.status.value === 'connected' && this.state.auth.value === 'authenticated'
  }
  get initialRunId() {
    return this.link.run_id
  }
  openRun(runId) {
    return this.sendCommand(openRunCmd(runId))
  }
  closeRun(runId) {
    return this.sendCommand(closeRunCmd(runId))
  }

  async connect() {
    this.attach()
  }
  /** (Re)authenticated: what the real connection does once `session_token` arrives. */
  attach() {
    if (this.closed) return
    this.state.status.value = 'connected'
    this.state.auth.value = 'authenticated'
    this.state.hostFeatures.value = []
    this.opts.onToken?.('token-fx')
    if (!this.opts.ipc) this.state.authEpoch.value += 1
    host.current?.onConnect?.(this)
  }
  /** The Host reported a gap in the live stream (after the real class's throttle). */
  gap() {
    this.state.streamGaps.value += 1
  }
  /** The socket dropped (reconnect window open). */
  drop() {
    this.state.status.value = 'reconnecting'
    this.opts.onLinkDown?.()
  }

  sendCommand(cmd) {
    if (this.closed || this.state.status.value !== 'connected') return false
    this.sent.push(cmd)
    queueMicrotask(() => host.current?.onCommand?.(this, cmd))
    return true
  }

  /** One decrypted frame from the Host. */
  deliver(json) {
    const payload = parseStreamPayload(json)
    if (!payload) {
      this.state.decodeErrors.value += 1
      return
    }
    this.state.live.value = true
    this.onStream(payload)
  }

  submitOtp() {}
  forceReconnect() {}
  wakeReconnect() {}
  close() {
    this.closed = true
    this.state.status.value = 'closed'
  }
}
