// A side chat's own log, read whole into its panel (SE-25). No page cap: a
// long side chat must still show its newest turns and its context-lost mark.

/** Records per forward read of a side chat's own log (the backend's maximum, `log_page.rs` MAX_LIMIT). */
export const SIDE_CHAT_PAGE_LIMIT = 500

type ForwardPage = { records: string[]; cursor: number; has_more: boolean }

/** Every record of a log from `from` to its end; stops early only on a cursor that does not move. */
export async function readLogFrom(readPage: (after: number) => Promise<ForwardPage>, from: number): Promise<string[]> {
  const records: string[] = []
  let after = from
  for (;;) {
    const page = await readPage(after)
    records.push(...page.records)
    if (!page.has_more || page.cursor <= after) return records
    after = page.cursor
  }
}
