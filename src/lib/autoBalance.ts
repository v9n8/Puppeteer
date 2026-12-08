// Rules of the auto-balance blocks in Settings → Accounts (AU-25), one per
// engine (Claude, Codex). The backend verdict is `BalanceRecommendation`
// (`get_claude_balance` / `get_codex_balance`); only the fields read here.

export interface BalanceVerdict {
  should_swap: boolean
  recommended_id: string | null
  current_default_id: string | null
}

/** The block shows once there are two managed accounts to balance between. */
export function showsAutoBalance(managedCount: number): boolean {
  return managedCount >= 2
}

/** The toggle is on unless saved as "false" (unset reads as the default, "false"). */
export function isAutoBalanceOn(value: string | undefined): boolean {
  return value !== undefined && value !== 'false'
}

/** The label of the account the verdict suggests as default, or null when there is nothing to suggest. */
export function balanceSuggestion(
  b: BalanceVerdict | null | undefined,
  accounts: { id: string; label: string }[],
): string | null {
  if (!b || !b.should_swap || !b.recommended_id || b.recommended_id === b.current_default_id) return null
  return accounts.find((a) => a.id === b.recommended_id)?.label ?? ''
}
