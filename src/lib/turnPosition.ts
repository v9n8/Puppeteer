// Where the reader sits among the user's prompts (composables/useTurnNavigator.ts,
// the `n/N` counter and "Top" button in views/RunView.vue). Kept free of Vue /
// DOM imports so it can be unit-tested with `node --test`.

/**
 * Index of the last turn whose top is at or above `anchor`, or -1 when every
 * turn is below it (the reader is above the first one). `topAt(i)` is turn i's
 * top relative to the scroll container's visible top edge — the turns are in
 * document order, so those tops never decrease. Binary search, so a caller
 * reading tops from the DOM touches O(log n) rects instead of every turn's.
 */
export function turnIndexAt(count: number, topAt: (i: number) => number, anchor: number): number {
  let lo = 0
  let hi = count - 1
  let found = -1
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    if (topAt(mid) <= anchor) {
      found = mid
      lo = mid + 1
    } else {
      hi = mid - 1
    }
  }
  return found
}

/** Navigator counter: `n/N` (1-based), or `–/N` above the first prompt. */
export function turnCounterLabel(seq: number, total: number): string {
  return `${seq < 0 ? '–' : seq + 1}/${Math.max(total, seq + 1)}`
}

/**
 * Whether the reader has left the start of the log, i.e. "Top" has somewhere
 * to go. True when the loaded window starts after the session's first prompt,
 * or when the first loaded prompt has scrolled past the top edge. Landing on
 * the first prompt (a small positive gap above it) counts as being at the top.
 */
export function isAwayFromTop(windowStartsLater: boolean, firstTurnTop: number | null): boolean {
  return windowStartsLater || (firstTurnTop !== null && firstTurnTop < 0)
}

/**
 * Session-prompt index of the first prompt in a window loaded from byte
 * `offset`: the number of prompts that start before it. A prompt whose offset
 * is unknown (not scanned yet) is not counted.
 */
export function promptsBefore(promptOffsets: readonly (number | undefined)[], offset: number): number {
  return promptOffsets.filter((o) => typeof o === 'number' && o < offset).length
}

/**
 * Session-prompt index of the first loaded prompt of a window that reaches the
 * log's end. With the byte `start` it was loaded from: the prompts starting
 * before it, so prompts written after `turns` was scanned do not shift it.
 * Without (`null`): the loaded prompts are taken as the tail of `turns`.
 */
export function windowFirstSeq(turns: readonly { offset?: number }[], loadedCount: number, start: number | null): number {
  return start === null ? Math.max(0, turns.length - loadedCount) : promptsBefore(turns.map((t) => t.offset), start)
}

/**
 * The prompt navigator's list: the whole-session scan, then the loaded prompts
 * it predates (label and send time). A copy loaded from byte `start` holds the scanned
 * prompts from there on first, so the loaded prompts past those were sent
 * since. Without a start, or before the scan: the scan when it has at least as
 * many prompts as are loaded, else the loaded labels. Nothing to add keeps the
 * scan itself, so a computed over the list sees no change.
 */
export function navList(
  scanned: { label: string; offset?: number; at?: number }[],
  loaded: readonly { label: string; at?: number }[],
  start: number | null,
): { label: string; offset?: number; at?: number }[] {
  const labels = (from: number) => loaded.slice(from).map(({ label, at }) => (at === undefined ? { label } : { label, at }))
  if (start === null || !scanned.length) return scanned.length >= loaded.length && scanned.length > 0 ? scanned : labels(0)
  const sent = labels(scanned.length - promptsBefore(scanned.map((t) => t.offset), start))
  return sent.length ? [...scanned, ...sent] : scanned
}

/**
 * 1-based number of the prompt a record at byte `offset` belongs to: the prompts
 * starting at or before it. Null before the first prompt or when no prompt
 * offset is known yet.
 */
export function turnAtOffset(promptOffsets: readonly (number | undefined)[], offset: number): number | null {
  const n = promptOffsets.filter((o) => typeof o === 'number' && o <= offset).length
  return n > 0 ? n : null
}

/**
 * Index, among the prompts of a copy holding the log from byte `start` to its
 * end, of the prompt a record at byte `offset` belongs to. Counted from the
 * copy's start, so prompts written after `promptOffsets` was scanned do not
 * shift it. -1 when the record comes before the copy's first prompt.
 */
export function loadedTurnAtOffset(promptOffsets: readonly (number | undefined)[], start: number, offset: number): number {
  return promptOffsets.filter((o) => typeof o === 'number' && o >= start && o <= offset).length - 1
}

/**
 * Whether a scanned prompt starts after byte `offset`. The scan is a prefix of
 * the log, so then every prompt before the offset is in it; otherwise a prompt
 * written since the scan may sit before the offset.
 */
export function hasPromptAfter(promptOffsets: readonly (number | undefined)[], offset: number): boolean {
  return promptOffsets.some((o) => typeof o === 'number' && o > offset)
}

/**
 * Whether the prompt scan may number one of the hits at byte `hitOffsets`
 * wrong, so it is worth reading again. Prompts sent since the scan are listed
 * without an offset (`navList`), so a hit with no scanned prompt after it may
 * sit in one of them and would get the last scanned prompt's number. False
 * when every listed prompt is scanned, or before the scan (no offset known).
 */
export function hitsPastScan(turns: readonly { offset?: number }[], hitOffsets: readonly number[]): boolean {
  const offsets = turns.map((t) => t.offset)
  return offsets.some((o) => o === undefined) && offsets.some((o) => typeof o === 'number') &&
    hitOffsets.some((h) => !hasPromptAfter(offsets, h))
}
