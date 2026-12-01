// Paging the older part of a run's log in above what a pane has loaded, until
// the record at a target byte offset is in (a prompt picked from the jump list,
// a remembered scroll spot, a search hit). The newest records stay loaded, so
// scrolling down from the landing still reaches the end of the log. Each read
// is one bounded page — the backend stops a read at 500 records or 4 MB — so a
// multi-MB log never crosses IPC in one call. Kept free of Vue so it runs under
// `node --test`.

/** Records per read: the backend's ceiling, so a long walk takes few round trips. */
export const PAGE_BACK_RECORDS = 500

/** Reads before giving up (500 records each: far past any log seen so far). */
export const PAGE_BACK_MAX_PAGES = 500

/**
 * Why a walk ended. `loaded`: the target is in. `start`: nothing older is left.
 * `cap`: the page limit was hit. `stalled`: a read did not move back.
 * `failed`: a read threw (see `error`).
 */
export type PageBackStop = 'loaded' | 'start' | 'cap' | 'stalled' | 'failed'

/** Where the loaded part starts: its first record's byte offset, and whether older ones remain. */
export interface PageBackState {
  cursor: number
  hasMore: boolean
  /** Pages read so far. */
  pages: number
}

/** One page as `getRunLogPage` returns it (records oldest first). */
export interface PageBackRead {
  records: string[]
  cursor: number
  has_more: boolean
}

export interface PageBackResult {
  stop: PageBackStop
  /** Every record read, oldest first; they end where the loaded part started. */
  records: string[]
  cursor: number
  hasMore: boolean
  pages: number
  error?: unknown
}

/** Why to stop paging back toward byte `target`, or null to read another page. */
export function pageBackStop(s: PageBackState, target: number, maxPages: number): PageBackStop | null {
  if (s.cursor <= target) return 'loaded'
  if (!s.hasMore) return 'start'
  if (s.pages >= maxPages) return 'cap'
  return null
}

/**
 * Read pages older than `from.cursor` until the record at byte `target` is in.
 * The records come back joined, to be put in front of the loaded part in one
 * go (one render instead of one per page).
 */
export async function readBackTo(
  target: number,
  from: { cursor: number; hasMore: boolean },
  read: (before: number, limit: number) => Promise<PageBackRead>,
  maxPages = PAGE_BACK_MAX_PAGES,
): Promise<PageBackResult> {
  const pages: string[][] = []
  let s: PageBackState = { cursor: from.cursor, hasMore: from.hasMore, pages: 0 }
  let stop = pageBackStop(s, target, maxPages)
  let error: unknown
  while (stop === null) {
    let page: PageBackRead
    try {
      page = await read(s.cursor, PAGE_BACK_RECORDS)
    } catch (e) {
      stop = 'failed'
      error = e
      break
    }
    // A read that does not move back would repeat forever.
    if (page.cursor >= s.cursor) {
      stop = 'stalled'
      break
    }
    pages.unshift(page.records)
    s = { cursor: page.cursor, hasMore: page.has_more, pages: s.pages + 1 }
    stop = pageBackStop(s, target, maxPages)
  }
  return { stop, records: pages.flat(), cursor: s.cursor, hasMore: s.hasMore, pages: s.pages, error }
}
