/**
 * Height of a text field that grows with its text and that the user can also
 * size by hand (UX-65): the text grows it up to `cap`, then it scrolls; a height
 * the user dragged is a floor it never shrinks below, and may exceed the cap.
 */
export function autoGrowHeight(contentHeight: number, cap: number, manual: number | null = null): number {
  const grown = Math.min(contentHeight, cap)
  return manual != null && manual > grown ? manual : grown
}

/** A dragged height kept within `min` and `max` (rounded to whole pixels). */
export function clampDragHeight(height: number, min: number, max: number): number {
  return Math.round(Math.min(Math.max(height, min), Math.max(min, max)))
}

/** The main composer's drag bounds: 44 px up to 70 % of the window. */
export const COMPOSER_MIN_PX = 44
export function composerMaxHeight(viewportHeight: number): number {
  return Math.round(viewportHeight * 0.7)
}

/** One arrow-key step of the composer's resize grip (UX-221). */
export const COMPOSER_KEY_STEP_PX = 24

/**
 * A height one key step on: ArrowUp taller, ArrowDown shorter, clamped as a drag;
 * any other key null. A key never moves against its direction: a floor above
 * this window's cap (set in a taller one) stays on ArrowUp.
 */
export function stepDragHeight(height: number, key: string, step: number, min: number, max: number): number | null {
  if (key !== 'ArrowUp' && key !== 'ArrowDown') return null
  const next = clampDragHeight(height + (key === 'ArrowUp' ? step : -step), min, max)
  return key === 'ArrowUp' ? Math.max(height, next) : Math.min(height, next)
}
