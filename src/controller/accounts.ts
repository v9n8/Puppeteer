/**
 * The run-settings account select of the Controller composer, for Claude and
 * Codex (pure, so `node --test` covers it). Each engine offers only its own
 * accounts, and a pick goes to that engine's `set_run_meta` field, so a Claude
 * id is never sent for a Codex run (or the reverse).
 */
import { showSharedCodexLogin } from '../lib/engineAccounts.ts'
import { markDefault } from '../lib/defaultMark.ts'
import type { ClaudeAccountChoice } from './protocol.ts'

/** Account choices from a Host frame: malformed rows dropped, non-secret fields only. */
export function parseAccountChoices(v: unknown): ClaudeAccountChoice[] {
  return (Array.isArray(v) ? v : [])
    .filter((a): a is Record<string, unknown> => !!a && typeof a === 'object')
    .filter((a) => typeof a.id === 'string' && typeof a.label === 'string')
    .map((a) => ({
      id: a.id as string,
      label: a.label as string,
      is_default: a.is_default === true,
      email: typeof a.email === 'string' ? a.email : null,
    }))
}

/** One engine's accounts on the Host and the run's own pick (`''` = none). */
export interface AccountSide {
  choices: readonly ClaudeAccountChoice[]
  id: string
  sharedAuthFile?: boolean
}

export interface AccountPicker {
  /** Which `set_run_meta` field a pick goes to; null = no select. */
  field: 'claude' | 'codex' | null
  options: { value: string; label: string; isDefault?: boolean }[]
  shownId: string
  /** The run's own pick, for the trigger badge. */
  pickedLabel: string | null
}

export function accountPicker(
  engine: string,
  claude: AccountSide,
  codex: AccountSide,
  labels: { globalClaude: string; sharedCodex: string },
): AccountPicker {
  const field = engine === 'codex' ? 'codex' : 'claude'
  const side = field === 'codex' ? codex : claude
  const defaultId = side.choices.find((a) => a.is_default)?.id ?? ''
  const showOwn = field === 'codex'
    ? showSharedCodexLogin(side.choices, side.sharedAuthFile ?? null)
    : !defaultId
  const pickedLabel = field === 'codex' && !side.id && showOwn
    ? labels.sharedCodex
    : side.choices.find((a) => a.id === side.id)?.label ?? null
  if (side.choices.length === 0 && !side.id) return { field: null, options: [], shownId: '', pickedLabel }

  const opts: { value: string; label: string }[] = side.choices.map((a) => ({
    value: a.id,
    label: a.label + (a.email ? ` · ${a.email}` : ''),
  }))
  // An account the Host no longer lists (revoked/renamed) must still render, or
  // the selector would silently show someone else's account as selected.
  if (side.id && !opts.some((o) => o.value === side.id)) opts.unshift({ value: side.id, label: side.id })
  if (showOwn) {
    opts.unshift({ value: '', label: field === 'codex' ? labels.sharedCodex : labels.globalClaude })
  }
  const shownId = field === 'codex' ? side.id : side.id || defaultId
  return { field, options: markDefault(opts, defaultId), shownId, pickedLabel }
}
