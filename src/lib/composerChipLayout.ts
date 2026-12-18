// Which composer chips fold into the Run options popover (V3-34). The Effort and
// Response style chips go (and the engine / account chips lose their labels)
// always when the Session pane is under 700px, and above that only when the
// full toolbar row does not fit: the start group at its full width, the gap and
// the end group (Cancel / Steer / Queue / Run / Send / Rewind) as it is now.
// Measured, because the checklist, the account name and translated labels vary,
// and the end group grows and shrinks while a turn runs.
// No input depends on the fold itself (the start width is the full one, the end
// group holds no chip), so folding can't make the row "fit" and flip back.
export const COMPACT_CHIPS_BELOW = 700

// All widths in CSS px, as measured; 0 = not measured yet.
export function hideOptionalChips(m: {
  paneWidth: number
  rowWidth: number
  startFull: number
  endNow: number
  gap: number
}): boolean {
  if (m.paneWidth < COMPACT_CHIPS_BELOW) return true
  // Not measured yet: show the full layout so it can be measured.
  if (!m.startFull || !m.rowWidth) return false
  return m.startFull + m.gap + m.endNow > m.rowWidth
}
