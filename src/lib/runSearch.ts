// The History list's free-text search. Matching is done on what the row shows
// (title/label, engine, status, run type, issue/PR number) plus, from 4 characters,
// the run and session ids, so whatever the user reads in the list — or pastes from
// a log or a terminal — finds the row. Structural input so the node tests need no
// Vue or store import.

export interface SearchableRun {
  id: string
  session_id: string | null
  title: string | null
  engine: string
  status: string
  run_type: string
  ref_number: number | null
}

// Ids are hex UUIDs: a 1–3 character query (e.g. `42`) would hit many rows
// through them by chance, so ids join the match only from this length.
const MIN_ID_QUERY_LENGTH = 4

/** Case-insensitive substring match of `query` (already trimmed) against the run. */
export function runMatchesSearch(run: SearchableRun, label: string, query: string): boolean {
  const fields = [
    label,
    run.title ?? '',
    run.engine,
    run.status,
    run.run_type,
    run.ref_number != null ? `#${run.ref_number}` : '',
  ]
  if (query.length >= MIN_ID_QUERY_LENGTH) fields.push(run.id, run.session_id ?? '')
  return fields.join(' ').toLowerCase().includes(query.toLowerCase())
}
