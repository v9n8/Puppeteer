// The session header's "expand / fold all" (components/sessions/SessionHeaderTools.vue)
// acts once, on what the log shows at the click: it overrides every turn block's
// choice, and turns that arrive later start folded as usual. Kept free of Vue /
// DOM / `@/` imports so it can be unit-tested with `node --test`.

interface EntryLike {
  kind: string
}

/**
 * The per-block choices and the opened thinking entries one click leaves.
 * Thinking is kept by identity (pass raw entries), so one that mounts later —
 * its block was folded at the click — still opens, and a new one does not.
 */
export function applyStepsCommand(
  blockIds: readonly number[],
  entries: readonly EntryLike[],
  open: boolean,
): { choice: Record<number, boolean>; thinking: WeakSet<object> } {
  const choice: Record<number, boolean> = {}
  for (const id of blockIds) choice[id] = open
  const thinking = new WeakSet<object>()
  if (open) for (const e of entries) if (e.kind === 'thinking') thinking.add(e)
  return { choice, thinking }
}
