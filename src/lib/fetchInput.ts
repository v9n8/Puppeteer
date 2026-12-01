// What the run screen's Fetch box accepts, as pure rules: the switch guard
// asks about unsaved edits only for an input that can actually fetch.

/** The issue number typed for a PR with no linked issue, or null when it is not one. */
export function linkedIssueNumber(input: string): number | null {
  const n = parseInt(input.trim())
  return isNaN(n) || n <= 0 ? null : n
}
