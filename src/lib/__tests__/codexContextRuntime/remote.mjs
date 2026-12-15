// Remote desktop: the real `startRemoteIpc` (src/lib/ipc/remote.ts) builds the
// real `IpcCore`; the app's `invoke` / `listen` reach it through the real shim
// (src/lib/ipc/core.ts, event.ts). The relay transport is ./connection.mjs and
// the controlled Puppeteer is the fixture backend answering `ipc_invoke` with
// `ipc_result` and forwarding subscribed events as `ipc_event` frames.
import { installTauri } from './tauri.mjs'

export async function startRemoteDesktop(vite, fixture, backend) {
  const { startRemoteIpc } = await vite.load('src/lib/ipc/remote.ts')
  const subscribed = new Set()
  /** App commands the controlled Puppeteer ran, in order. */
  const ipcCalls = []
  let conn = null
  fixture.host.current = {
    onConnect(c) {
      conn = c
    },
    async onCommand(c, cmd) {
      if (cmd.action === 'ipc_listen') subscribed.add(cmd.event)
      else if (cmd.action === 'ipc_unlisten') subscribed.delete(cmd.event)
      if (cmd.action !== 'ipc_invoke') return
      ipcCalls.push({ cmd: cmd.cmd, args: cmd.args })
      try {
        const value = await backend.handle(cmd.cmd, cmd.args)
        c.deliver({ kind: 'ipc_result', id: cmd.id, ok: true, value })
        // What the host's update_setting does for a remote bridge (commands/settings.rs).
        if (cmd.cmd === 'update_setting') emit('settings:changed', { keys: [cmd.args.key] })
      } catch (error) {
        c.deliver({ kind: 'ipc_result', id: cmd.id, ok: false, error: String(error) })
      }
    },
  }
  function emit(event, payload) {
    if (!conn || !subscribed.has(event)) return false
    conn.deliver({ kind: 'ipc_event', event, payload })
    return true
  }
  // This machine's own bridge: only window plumbing and the remote windows' bus.
  const local = installTauri((cmd) => (cmd === 'plugin:window|get_all_windows' ? [] : null))
  const client = startRemoteIpc(
    { relay_url: 'wss://relay.fixture.invalid', host_fingerprint: 'f0'.repeat(32), rendezvous_code: 'rv-fx', run_id: 'run-fx-1', link_secret: '0a'.repeat(32) },
    'token-fx',
  )
  return {
    local, ipcCalls, subscribed, emit,
    close() {
      client.close()
      fixture.host.current = null
    },
  }
}
