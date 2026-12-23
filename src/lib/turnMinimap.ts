// The prompt minimap beside the log's scroll buttons (components/sessions/TurnMinimap.vue):
// one mark per prompt of the session, placed by order rather than by scroll
// height, so a paged log (only a window of it in the DOM) needs no measuring.
// Pure (no Vue / i18n imports) so it can be unit-tested with `node --test`.

/** Fewer prompts than this: the ↑ / ↓ buttons are enough. */
export const MIN_PROMPTS = 3
/** Narrower log (px): the gutter and the tooltip would crowd the text. */
export const MIN_WIDTH = 480
/** Least space (px) between two marks; denser prompts share a mark. */
export const MIN_GAP = 3
/** Share of the log's height the strip may take. */
export const MAX_SHARE = 0.4
/** Height (px) kept below the strip for the button column (Top, navigator, Latest, Side chat) and some air. */
export const COLUMN_RESERVE = 240
/** A shorter strip is no use: it hides instead. */
export const MIN_STRIP = 48

/** A mark at `top` px from the strip's top, standing for prompts `first`…`last` (0-based, inclusive). */
export interface MinimapMark {
  top: number
  first: number
  last: number
}

/** Strip height for a log `paneHeight` px tall, or 0 when there is no room for it. */
export function stripHeight(paneHeight: number): number {
  const h = Math.floor(Math.min(paneHeight * MAX_SHARE, paneHeight - COLUMN_RESERVE))
  return h < MIN_STRIP ? 0 : h
}

/** Whether the strip shows: enough prompts, a wide and tall enough log, and a mouse-like pointer. */
export function minimapVisible(count: number, width: number, height: number, finePointer: boolean): boolean {
  return count >= MIN_PROMPTS && width >= MIN_WIDTH && stripHeight(height) > 0 && finePointer
}

/**
 * Marks for `count` prompts on a strip `height` px tall: one per prompt while
 * they keep `minGap` apart, else that many evenly filled marks, each prompt in
 * exactly one.
 */
export function minimapMarks(count: number, height: number, minGap = MIN_GAP): MinimapMark[] {
  if (count <= 0 || height <= 0) return []
  const slots = Math.max(1, Math.floor(height / minGap))
  const n = Math.min(count, slots)
  const marks: MinimapMark[] = []
  for (let b = 0; b < n; b++) {
    marks.push({
      top: ((b + 0.5) * height) / n,
      first: Math.floor((b * count) / n),
      last: Math.floor(((b + 1) * count) / n) - 1,
    })
  }
  return marks
}

/** Index of the mark holding prompt `seq`; -1 when no mark does. */
export function markIndexOf(marks: readonly MinimapMark[], seq: number): number {
  let lo = 0
  let hi = marks.length - 1
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    const m = marks[mid]
    if (seq < m.first) hi = mid - 1
    else if (seq > m.last) lo = mid + 1
    else return mid
  }
  return -1
}

/** Prompt nearest to pointer `y` on the strip, so a shared mark still picks one prompt; -1 without prompts. */
export function seqAtY(y: number, count: number, height: number): number {
  if (count <= 0 || height <= 0) return -1
  return Math.min(count - 1, Math.max(0, Math.floor((y / height) * count)))
}

/**
 * Prompt a click on the strip opens. A pointer click (`pointerY` px from the
 * strip's top) takes the prompt under it, anywhere on the strip, so it always
 * matches the tooltip; Enter / Space on a mark (`pointerY` null) takes that
 * mark's first prompt. -1 for none.
 */
export function stripClickSeq(pointerY: number | null, mark: MinimapMark | undefined, count: number, height: number): number {
  if (pointerY === null) return mark?.first ?? -1
  return seqAtY(pointerY, count, height)
}

/** Pixels per wheel line (`deltaMode` 1), as browsers scroll a line. */
export const WHEEL_LINE_PX = 16

/**
 * Pixels the log scrolls for a wheel event over the strip (the strip is not
 * inside the scroller, so the wheel would otherwise do nothing there). Wheel
 * units differ by webview, hence `deltaMode`; ctrl+wheel is a pinch / zoom, not a scroll.
 */
export function wheelScrollPx(e: { deltaY: number; deltaMode: number; ctrlKey: boolean }, pageHeight: number): number {
  if (e.ctrlKey) return 0
  if (e.deltaMode === 1) return e.deltaY * WHEEL_LINE_PX
  if (e.deltaMode === 2) return e.deltaY * pageHeight
  return e.deltaY
}

/** Next focused mark for a key (roving tabindex): arrows step, Home / End jump; null for other keys. */
export function rovingIndex(current: number, key: string, count: number): number | null {
  if (count <= 0) return null
  switch (key) {
    case 'ArrowUp':
      return Math.max(0, current - 1)
    case 'ArrowDown':
      return Math.min(count - 1, current + 1)
    case 'Home':
      return 0
    case 'End':
      return count - 1
    default:
      return null
  }
}
