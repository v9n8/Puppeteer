/** How long a data search waits after the last keystroke before it runs. */
export const SEARCH_DEBOUNCE_MS = 1000

/**
 * Delay before `typed` becomes the applied search: none when the box is empty
 * (clearing shows everything at once) or when it only differs from what is applied
 * by surrounding spaces (nothing would change), else `ms`.
 */
export function searchApplyDelay(typed: string, applied: string, ms = SEARCH_DEBOUNCE_MS): number {
  const next = typed.trim()
  return next === '' || next === applied.trim() ? 0 : ms
}
