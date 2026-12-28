// Display helper for engine ids, shared by the session, model-picker and notification UI.

/** Engine ids are lower-case CLI names; the chip shows them capitalised (claude → Claude). */
export function engineLabel(id: string): string {
  return id.charAt(0).toUpperCase() + id.slice(1)
}
