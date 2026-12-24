// A side chat's permission prompt follows its main session (SE-12): the native
// notification names and opens the main session (with the side chat shown),
// and the dock and the tray count the prompt on the main session's row. The
// side chat itself is a hidden run: nothing ever opens it on its own.

/** Where a waiting prompt notifies: the run to open, and the side chat to show there. */
export interface NotifyTarget {
  runId: string
  sideRunId: string | null
}

export interface NotifyTargetInput {
  /** The run the prompt belongs to. */
  runId: string
  /** Its main session when the run is a side chat, else null. */
  sideOf: string | null
  /** The run on screen (the route's run). */
  activeRunId: string | null
  /** The main session's panel shows this side chat. */
  sideShown: boolean
  /** The main window has the focus. */
  focused: boolean
  /** Its side chat window (SE-41) has the focus and shows this side chat. */
  shownElsewhere?: boolean
}

/**
 * Where a prompt of `runId` notifies, or null when the user is already looking
 * at it: a session on screen, or a side chat shown beside its main session in
 * the focused window, or in its own focused window.
 */
export function notifyTargetFor(i: NotifyTargetInput): NotifyTarget | null {
  if (!i.sideOf) return i.runId === i.activeRunId ? null : { runId: i.runId, sideRunId: null }
  if (i.shownElsewhere) return null
  if (i.sideOf === i.activeRunId && i.sideShown && i.focused) return null
  return { runId: i.sideOf, sideRunId: i.runId }
}

/** A main session's side chat panel as notifications see it: its tabs (SE-08) and the one shown. */
export interface SideChatPanelView {
  tabs: readonly { key: string; side: { id: string } | null }[]
  activeKey: string | null
  visible: boolean
}

/** [main run id, the side chat id of every tab], for `sideChatMainBySide`; a tab still forking has none. */
export function sideChatPanels(
  byMain: Iterable<readonly [mainRunId: string, panel: Pick<SideChatPanelView, 'tabs'>]>,
): [string, string[]][] {
  return [...byMain].map(([main, st]) => [main, st.tabs.flatMap((tab) => (tab.side ? [tab.side.id] : []))])
}

/** The panel shows side chat `sideRunId`: it is visible and that side chat's tab is the active one. */
export function sideChatShowing(st: SideChatPanelView | undefined, sideRunId: string): boolean {
  return !!st?.visible && st.tabs.some((tab) => tab.key === st.activeKey && tab.side?.id === sideRunId)
}

/**
 * A click on side chat `sideRunId`'s prompt: its tab becomes the active one and
 * the panel shows and takes the focus. False, nothing changed, when no tab has it.
 */
export function revealSideChatTab(st: SideChatPanelView & { focusSeq: number }, sideRunId: string): boolean {
  const tab = st.tabs.find((t) => t.side?.id === sideRunId)
  if (!tab) return false
  st.activeKey = tab.key
  st.visible = true
  st.focusSeq++
  return true
}

/** Where a parked notification click on a side chat stands with its main session's panel. */
export interface SideChatRevealInput {
  /** The panel's tabs are loaded (`side_chat_list` read once). */
  loaded: boolean
  /** A tab shows the side chat. */
  hasTab: boolean
  /** The open side chats were listed for this click already. */
  listed: boolean
  /** A list may add tabs now (`sideChatCanRelist`: no fork being made). */
  canRelist: boolean
}

/**
 * The next step of a click the panel could not apply at once: `load` the tabs
 * (also after a failed list: the click waits for one that works), `select` its
 * tab, `relist` (a session merge moved it here after the tabs were loaded),
 * `wait` for a fork being made, or `drop` it once a fresh list lacks it too.
 */
export function sideChatRevealStep(i: SideChatRevealInput): 'load' | 'select' | 'relist' | 'wait' | 'drop' {
  if (!i.loaded) return 'load'
  if (i.hasTab) return 'select'
  if (i.listed) return 'drop'
  return i.canRelist ? 'relist' : 'wait'
}

/**
 * Side run id → main run id: from the backend's flag on queued prompts (known
 * even after a restart), then from the side chat panels the app has open.
 */
export function sideChatMainBySide(
  sessions: Iterable<{ runId: string; permissionQueue: readonly { side_of_run_id?: string | null }[] }>,
  panels: Iterable<readonly [mainRunId: string, sideRunIds: readonly string[]]>,
): Map<string, string> {
  const out = new Map<string, string>()
  for (const s of sessions) {
    const main = s.permissionQueue.find((r) => r.side_of_run_id)?.side_of_run_id
    if (main) out.set(s.runId, main)
  }
  for (const [main, sides] of panels) {
    for (const side of sides) if (!out.has(side)) out.set(side, main)
  }
  return out
}

/**
 * Dock / tray rows without side chats: a side chat's open prompts are added to
 * its main session's row, made with `fallback` when the main session has none.
 */
export function foldSideChatPending<T extends { runId: string; projectId: string; pending: number }>(
  items: readonly T[],
  mainBySide: ReadonlyMap<string, string>,
  fallback: (mainRunId: string, projectId: string) => T,
): T[] {
  const out: T[] = []
  const owed = new Map<string, { projectId: string; pending: number }>()
  for (const item of items) {
    const main = mainBySide.get(item.runId)
    if (!main) {
      out.push(item)
      continue
    }
    if (item.pending <= 0) continue
    const sum = owed.get(main)
    owed.set(main, { projectId: item.projectId, pending: (sum?.pending ?? 0) + item.pending })
  }
  for (const [main, { projectId, pending }] of owed) {
    const at = out.findIndex((r) => r.runId === main)
    if (at >= 0) out[at] = { ...out[at], pending: out[at].pending + pending }
    else out.push({ ...fallback(main, projectId), pending })
  }
  return out
}

/**
 * `sideChatPanels` plus the side chats known without a loaded panel (`detached`,
 * side → main: re-attached after a webview reload), so the dock, the tray and
 * the notices treat them as their main session's. The loaded panels come first.
 */
export function sideChatPanelsWith(
  panels: [string, string[]][],
  detached: ReadonlyMap<string, string>,
): [string, string[]][] {
  return [...panels, ...[...detached].map(([side, main]): [string, string[]] => [main, [side]])]
}

/** A side chat kept as a session: its open prompts stop naming the main session. */
export function clearSideOfPrompts(queue: { side_of_run_id?: string | null }[]): void {
  for (const req of queue) req.side_of_run_id = null
}
