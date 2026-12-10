// Live output of a running command (item/commandExecution/outputDelta) goes
// out as the same view-only `_puppeteer_task_output` part Claude's Bash tail
// sends, keyed by the item id the command's tool_use card carries. Deltas are
// joined per item and sent at most once per interval; the whole result still
// comes on item/completed, which drops what is pending so no live part follows
// it. Only the parent thread's deltas are shown (a sub-agent's are not).

// = src-tauri/src/runs/task_output.rs MAX_TEXT_BYTES: a bigger part is dropped there.
export const MAX_TEXT_BYTES = 262_144
export const INTERVAL_MS = 100

// Copy of sidecar/task-output-tail.mjs lastBytes: the sidecars ship as separate
// packages, so runtime code does not import across them. The last ≤ max UTF-8
// bytes of `text`, cut on a character boundary, or null when it already fits.
export function lastBytes(text, max) {
  if (Buffer.byteLength(text, 'utf8') <= max) return null
  const bytes = Buffer.from(text, 'utf8')
  let start = bytes.length - max
  while (start < bytes.length && (bytes[start] & 0xc0) === 0x80) start++
  return bytes.subarray(start).toString('utf8')
}

export function createCommandOutput({
  send,
  intervalMs = INTERVAL_MS,
  maxBytes = MAX_TEXT_BYTES,
  setTimer = setTimeout,
  clearTimer = clearTimeout,
}) {
  // itemId → { text, skipped, timer }: at most one capped buffer per running item.
  const items = new Map()

  function flush(id) {
    const pending = items.get(id)
    items.delete(id)
    if (!pending?.text) return
    send({ type: '_puppeteer_task_output', task_id: id, tool_use_id: id, text: pending.text, ...(pending.skipped && { skipped: true }) })
  }

  function note(msg, ownThread) {
    const p = msg?.params || {}
    if (msg?.method === 'item/completed') {
      const id = p.item?.id
      const pending = items.get(id)
      if (pending) { clearTimer(pending.timer); items.delete(id) }
      return
    }
    if (msg?.method !== 'item/commandExecution/outputDelta' || !ownThread) return
    const id = p.itemId
    if (typeof id !== 'string' || !id || typeof p.delta !== 'string' || !p.delta) return
    let pending = items.get(id)
    if (!pending) {
      pending = { text: '', skipped: false, timer: setTimer(() => flush(id), intervalMs) }
      // Never keeps the sidecar alive on its own.
      pending.timer?.unref?.()
      items.set(id, pending)
    }
    pending.text += p.delta
    const cut = lastBytes(pending.text, maxBytes)
    if (cut !== null) {
      pending.text = cut
      pending.skipped = true
    }
  }

  return { note }
}

// The sidecar's one instance, made on first use; index.mjs passes its `out`.
let live
export function noteCommandOutput(msg, ownThread, send) {
  live ??= createCommandOutput({ send })
  live.note(msg, ownThread)
}
