// Fake `window.__TAURI_INTERNALS__`: the lowest layer under `@tauri-apps/api`.
// The real `@tauri-apps/api/core` + `event` modules and the app's IPC shim run
// on top of it; only the native bridge (command execution, event bus) is fake.

/**
 * @param {(cmd: string, args: any) => unknown} handle answers an app command
 * (the backend); throw to reject like a failing command.
 */
export function installTauri(handle) {
  const callbacks = new Map()
  const listeners = new Map() // event -> Map(eventId -> callbackId)
  let nextId = 1
  /** Every app command in call order (plugin plumbing excluded). */
  const calls = []

  function emit(event, payload) {
    const subs = listeners.get(event)
    if (!subs) return 0
    for (const [eventId, cb] of [...subs]) callbacks.get(cb)?.({ event, id: eventId, payload })
    return subs.size
  }

  globalThis.window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(event, eventId) {
      listeners.get(event)?.delete(eventId)
    },
  }
  globalThis.window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
    transformCallback(cb, once = false) {
      const id = nextId++
      callbacks.set(id, (value) => {
        if (once) callbacks.delete(id)
        return cb?.(value)
      })
      return id
    },
    unregisterCallback(id) {
      callbacks.delete(id)
    },
    convertFileSrc: (path) => `asset://${path}`,
    async invoke(cmd, args = {}) {
      if (cmd === 'plugin:event|listen') {
        const eventId = nextId++
        if (!listeners.has(args.event)) listeners.set(args.event, new Map())
        listeners.get(args.event).set(eventId, args.handler)
        return eventId
      }
      if (cmd === 'plugin:event|unlisten') {
        listeners.get(args.event)?.delete(args.eventId)
        return null
      }
      if (cmd === 'plugin:event|emit' || cmd === 'plugin:event|emit_to') {
        emit(args.event, args.payload)
        return null
      }
      calls.push({ cmd, args })
      return handle(cmd, args)
    },
  }

  return {
    calls,
    emit,
    /** Number of live listeners for an event name. */
    listenerCount: (event) => listeners.get(event)?.size ?? 0,
  }
}
