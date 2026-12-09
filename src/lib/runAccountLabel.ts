export interface LabelledAccount {
  id: string
  label: string
}

/**
 * Label of the account a run used, or '' (no badge). An engine reads only its own
 * account id and list: a Claude run never shows a Codex account and vice versa.
 * A null id (legacy / default account) or a deleted account gives '' rather than a guess.
 */
export function engineAccountLabel(
  engine: string,
  claudeAccountId: string | null | undefined,
  codexAccountId: string | null | undefined,
  claudeAccounts: readonly LabelledAccount[],
  codexAccounts: readonly LabelledAccount[],
): string {
  if (engine !== 'claude' && engine !== 'codex') return ''
  const id = engine === 'claude' ? claudeAccountId : codexAccountId
  if (!id) return ''
  const list = engine === 'claude' ? claudeAccounts : codexAccounts
  return list.find((a) => a.id === id)?.label ?? ''
}
