// Keeps the MCP server list, the response styles and the model catalog in step
// across windows, like lib/accountsSync.ts does for accounts: each window has its
// own stores, so a list loaded in the main window would miss a change saved in
// the Settings window. The backend emits after each write (commands/lists_sync.rs),
// so a change made by a remote Controller arrives the same way.
// Pure on purpose: the Tauri `listen` is passed in (see stores/mcpServers.ts).
import { startKindSync, type KindChanged } from './accountsSync.ts'

/** Emitted by the backend after the list of `kind` was written. */
export const LISTS_CHANGED = 'lists:changed'

export type ListKind = 'mcp_servers' | 'response_styles' | 'model_catalog'

type Listen = (event: string, handler: (e: { payload: KindChanged<ListKind> }) => void) => Promise<unknown>

/** Re-read the `kind` list whenever the backend reports a change to it. */
export function startListsSync(listen: Listen, kind: ListKind, refresh: () => Promise<unknown>): Promise<unknown> {
  return startKindSync(listen, LISTS_CHANGED, kind, refresh)
}
