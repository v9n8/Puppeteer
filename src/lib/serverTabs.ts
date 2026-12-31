// The tabs of a server's detail pane (components/servers/ServerDetail.vue). The tab rides in
// `?tab=` of /servers (views/ServersView); Overview, the default, needs none. A new draft shows
// only Config. A tab exists only once its row is here, so `?tab=` naming a tab that is not
// built yet opens Overview. Adding a tab: its id in ServerTabId, a row (in display order), its
// component in ServerDetail.vue's panel, and `servers.tabs.<id>` in en and vi.

export type ServerTabId = 'overview' | 'config' | 'projects' | 'activity' | 'security'

export interface ServerTab {
  id: ServerTabId
  labelKey: string
  /** Shown for a new, unsaved draft. */
  showForDraft: boolean
}

export const SERVER_TABS: readonly ServerTab[] = [
  { id: 'overview', labelKey: 'servers.tabs.overview', showForDraft: false },
  { id: 'config', labelKey: 'servers.tabs.config', showForDraft: true },
  { id: 'projects', labelKey: 'servers.tabs.projects', showForDraft: false },
  { id: 'activity', labelKey: 'servers.tabs.activity', showForDraft: false },
  { id: 'security', labelKey: 'servers.tabs.security', showForDraft: false },
]

export const DEFAULT_SERVER_TAB: ServerTabId = 'overview'

/** The tabs a draft (`isDraft`) or a saved server shows, in order. */
export function visibleServerTabs(isDraft: boolean, tabs: readonly ServerTab[] = SERVER_TABS): ServerTab[] {
  return tabs.filter((tab) => !isDraft || tab.showForDraft)
}

/**
 * The tab to show for a `?tab=` value: a visible tab's id; otherwise Overview for a server and
 * the first visible tab (Config) for a draft. Arrays and other non-strings name no tab.
 */
export function serverTabFromQuery(value: unknown, isDraft: boolean, tabs: readonly ServerTab[] = SERVER_TABS): ServerTabId {
  const visible = visibleServerTabs(isDraft, tabs)
  const asked = visible.find((tab) => tab.id === value)
  if (asked) return asked.id
  if (visible.some((tab) => tab.id === DEFAULT_SERVER_TAB)) return DEFAULT_SERVER_TAB
  return visible[0]?.id ?? DEFAULT_SERVER_TAB
}

/** The query that keeps a tab: Overview, the default, needs none. */
export function serverTabQuery(tab: ServerTabId): Record<string, string> {
  return tab === DEFAULT_SERVER_TAB ? {} : { tab }
}
