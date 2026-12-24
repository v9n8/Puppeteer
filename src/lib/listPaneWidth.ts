// Width of a list-detail screen's left pane (UR-32): clamping and the
// remembered value. Pure so the limits can be tested without a DOM.

export const LIST_PANE_MIN = 224
export const LIST_PANE_MAX = 480
export const LIST_PANE_DEFAULT = 280
/** Arrow-key step of the drag handle. */
export const LIST_PANE_STEP = 16

export interface PaneBounds { min: number; max: number }
/** The list screens' limits; a pane with its own passes them instead. */
export const LIST_PANE_BOUNDS: PaneBounds = { min: LIST_PANE_MIN, max: LIST_PANE_MAX }

export function clampPaneWidth(px: number, bounds: PaneBounds = LIST_PANE_BOUNDS): number {
  if (!Number.isFinite(px)) return clampPaneWidth(LIST_PANE_DEFAULT, bounds)
  return Math.min(bounds.max, Math.max(bounds.min, Math.round(px)))
}

/** The stored width, or `fallback` when nothing usable is stored. */
export function parsePaneWidth(raw: string | null, fallback: number, bounds: PaneBounds = LIST_PANE_BOUNDS): number {
  if (raw === null || raw.trim() === '') return clampPaneWidth(fallback, bounds)
  const n = Number(raw)
  return Number.isFinite(n) ? clampPaneWidth(n, bounds) : clampPaneWidth(fallback, bounds)
}

/** `bounds` with the max lowered to the room left; the pane's min still wins. */
export function capPaneBounds(bounds: PaneBounds, room: number): PaneBounds {
  return { min: bounds.min, max: Math.min(bounds.max, Math.max(bounds.min, room)) }
}

/** The width a drag asks for: a left-edge handle widens its pane as it moves left. */
export function paneDragWidth(startWidth: number, dx: number, edge: 'left' | 'right'): number {
  return edge === 'left' ? startWidth - dx : startWidth + dx
}

/**
 * The width a key asks for, or null for other keys. An arrow moves the handle
 * (ARIA window splitter), so on a left-edge handle ← widens the pane.
 */
export function paneKeyWidth(key: string, width: number, bounds: PaneBounds, edge: 'left' | 'right'): number | null {
  const wider = edge === 'left' ? 'ArrowLeft' : 'ArrowRight'
  const narrower = edge === 'left' ? 'ArrowRight' : 'ArrowLeft'
  if (key === wider) return width + LIST_PANE_STEP
  if (key === narrower) return width - LIST_PANE_STEP
  if (key === 'Home') return bounds.min
  if (key === 'End') return bounds.max
  return null
}
