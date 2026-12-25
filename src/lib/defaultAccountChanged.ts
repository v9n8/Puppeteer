// The toast after a deleted default account handed over to another one (or to
// none): the backend broadcasts `accounts:default_changed` from the delete
// command (src-tauri/src/commands/account_default.rs) to every window, so a
// delete made in any window (Settings may have its own) is announced once, by
// the main window. Pure, unit-tested with
// `node --test src/lib/__tests__/defaultAccountChanged.test.mjs`.

/** Backend event (`DEFAULT_CHANGED_EVENT`). */
export const DEFAULT_CHANGED_EVENT = 'accounts:default_changed'

export type DefaultEngine = 'claude' | 'codex'

export interface DefaultChanged {
  engine: DefaultEngine
  fromLabel: string
  /** null: no account is left, so there is no default any more. */
  toLabel: string | null
  toStatus: string | null
}

const ENGINE_NAMES: Record<DefaultEngine, string> = { claude: 'Claude', codex: 'Codex' }

const isText = (v: unknown): v is string => typeof v === 'string' && v !== ''

/** The event payload; null when it is not one. */
export function parseDefaultChanged(payload: unknown): DefaultChanged | null {
  if (!payload || typeof payload !== 'object') return null
  const { engine, from_label, to_label, to_status } = payload as Record<string, unknown>
  if (engine !== 'claude' && engine !== 'codex') return null
  if (typeof from_label !== 'string') return null
  if (to_label !== null && !isText(to_label)) return null
  if (to_status !== null && typeof to_status !== 'string') return null
  return { engine, fromLabel: from_label, toLabel: to_label, toStatus: to_status }
}

/** The i18n key and params of the toast; any status but `ready` asks for a sign-in. */
export function defaultChangedMessage(change: DefaultChanged): { key: string; params: Record<string, string> } {
  const engine = ENGINE_NAMES[change.engine]
  if (change.toLabel === null) return { key: 'defaultAccount.none', params: { engine } }
  const key = change.toStatus === 'ready' ? 'defaultAccount.now' : 'defaultAccount.nowNeedsLogin'
  return { key, params: { engine, label: change.toLabel } }
}
