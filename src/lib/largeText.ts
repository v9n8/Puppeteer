// Pure helpers of the large-text renderer (components/fileViewer/renderers/
// LargeTextRenderer.vue): which rows a scroll position shows, which of them are
// still to be read, what a Tail tick found. No '@/' imports, so node --test
// loads it directly.

/** Scroll height the rows are scaled into past this (WebKit, WebView2 and WebKitGTK all handle it). */
export const MAX_SCROLL_PX = 8_000_000

export interface ScrollBox {
  viewport: number
  rowH: number
  lineCount: number
}

/** Rows to render for a scroll position, [first, last), and the px offset of row `first`.
 *  Past MAX_SCROLL_PX the scroll position maps to a fraction of the lines instead of px. */
export function scrollWindow(o: ScrollBox & { scrollTop: number; overscan: number }): { first: number; last: number; top: number; height: number } {
  const { scrollTop, viewport, rowH, lineCount, overscan } = o
  const natural = lineCount * rowH
  const height = Math.min(natural, MAX_SCROLL_PX)
  const shown = Math.ceil(viewport / rowH)
  const scaled = natural > MAX_SCROLL_PX
  const firstShown = scaled
    ? Math.round(Math.min(1, Math.max(0, scrollTop / (MAX_SCROLL_PX - viewport))) * Math.max(0, lineCount - shown))
    : Math.min(lineCount, Math.floor(Math.max(0, scrollTop) / rowH))
  const first = Math.max(0, firstShown - overscan)
  const last = Math.min(lineCount, firstShown + shown + overscan)
  const top = scaled ? Math.max(0, scrollTop) - (firstShown - first) * rowH : first * rowH
  return { first, last, top, height }
}

/** The scrollTop that puts `line` at the top of the view (inverse of scrollWindow). */
export function scrollTopFor(line: number, o: ScrollBox): number {
  const natural = o.lineCount * o.rowH
  if (natural <= MAX_SCROLL_PX) return line * o.rowH
  const span = Math.max(1, o.lineCount - Math.ceil(o.viewport / o.rowH))
  return (Math.min(line, span) / span) * (MAX_SCROLL_PX - o.viewport)
}

/** Missing contiguous [from, to) ranges of [first, last) given has(line). */
export function missingRanges(first: number, last: number, has: (i: number) => boolean): Array<[number, number]> {
  const out: Array<[number, number]> = []
  let start = -1
  for (let i = first; i < last; i++) {
    if (!has(i)) {
      if (start < 0) start = i
    } else if (start >= 0) {
      out.push([start, i])
      start = -1
    }
  }
  if (start >= 0) out.push([start, last])
  return out
}

export interface Stat {
  size: number
  mtimeMs: number
  lineCount: number
  /** The backend's index id: a new one means it indexed the file from the start again. */
  built: number
}

/** Tail tick decision: 'reset' when the file was cut shorter, rewritten in place
 *  (same size, new mtime), lost lines, or the backend indexed it from the start again. */
export function tailStep(prev: Stat, next: Stat): 'same' | 'grown' | 'reset' {
  if (next.built !== prev.built || next.size < prev.size || next.lineCount < prev.lineCount) return 'reset'
  if (next.size === prev.size) {
    return next.mtimeMs === prev.mtimeMs && next.lineCount === prev.lineCount ? 'same' : 'reset'
  }
  return 'grown'
}

/** Char column (the backend counts Unicode scalar values) → JS string index (UTF-16 units). */
export function charIndex(text: string, column: number): number {
  let i = 0
  for (let c = 0; c < column && i < text.length; c++) {
    i += (text.codePointAt(i) ?? 0) > 0xffff ? 2 : 1
  }
  return i
}

/** Tail starts on for log files. */
export function tailByDefault(path: string): boolean {
  return /\.(log|out)$/i.test(path)
}

/** Line numbers to drop so the cache keeps at most `maxLines`, the ones nearest [first, last). */
export function trimLineCache(keys: Iterable<number>, first: number, last: number, maxLines: number): number[] {
  const all = [...keys]
  if (all.length <= maxLines) return []
  const away = (k: number) => (k < first ? first - k : k >= last ? k - last + 1 : 0)
  return all.sort((a, b) => away(b) - away(a)).slice(0, all.length - maxLines)
}
