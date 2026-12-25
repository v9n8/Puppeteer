// The side chat chips of a composer draft (SE-46): full run ids, in the order
// added, no duplicates. Stored with the draft, a queued message and a returned
// one like its quotes; the prompt's "Referenced side chats" block is built from
// them at send (lib/sideChatRefs). No imports: node --test loads this file as is.

/** `ids` with `id` added at the end; null when it is there already. */
export function addSideChatChip(ids: readonly string[], id: string): string[] | null {
  return ids.includes(id) ? null : [...ids, id]
}

export function removeSideChatChip(ids: readonly string[], id: string): string[] {
  return ids.filter((s) => s !== id)
}

/** A stored list read back: strings only, non-empty, first of each kept, order kept; [] for anything else. */
export function sanitizeSideChatIds(raw: unknown): string[] {
  if (!Array.isArray(raw)) return []
  const out: string[] = []
  for (const id of raw) if (typeof id === 'string' && id && !out.includes(id)) out.push(id)
  return out
}

/** `{ sideChats }` when there are any, else `{}`: the field is absent on drafts without chips. */
export function sideChatsField(ids: readonly string[] | undefined): { sideChats?: string[] } {
  return ids?.length ? { sideChats: [...ids] } : {}
}
