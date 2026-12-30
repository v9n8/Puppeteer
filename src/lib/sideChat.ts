// Side chat (TU-09): a quick question beside a session, on a hidden fork of it
// (`runs::side_chat` in Rust). Which sessions offer one, what its refusals mean,
// what the panel does next, and the "Quote to main session" (was Bring back)
// quote it hands the main composer. Kept free of Vue / Tauri / `@/` imports so
// it can be unit-tested with `node --test`.
import { effectiveEffort } from './composerChips'
import { resolvePermissionMode, type EffortLevel } from './engineOptions'
import { firstEnabled, isModelOff, type EnabledModels } from './enabledModels'
import { conversationDigest, type DigestLabels } from './conversationDigest'
import { isHooksOffLog } from './hooksOffNotice'
import { CONTINUED_ELSEWHERE } from './mirroredSession'
import { QUOTE_EXCERPT_MAX_CHARS, entryOrTextQuote, type DraftQuote } from './quote'
import { resumeStyleFor } from './slashCommand'
import { sideChatDisplayTitle, sideChatKeptPrompt, sideChatNameInput, sideChatPromptTitle } from './sideChatPromptTitle'
import { isContextLostMark, parseStreamLogWindow, type StreamEntry } from './streamEvents'
import type { SideChatOutgoing } from './sideChatComposer'

/** An open side chat of a main session, one tab of its panel (`side_chat_list` / `side_chat_new`). */
export interface SideChat {
  id: string
  main_run_id: string
  project_id: string
  engine: string
  status: string
  session_id: string | null
  /** The user's name for it (rename, SE-60); null: titled from `prompt`. */
  title: string | null
  /** Byte offset of its log where its own turns start (before: the copied main session). */
  from: number
  /** False: the history is shown, but the model starts afresh. */
  conversation: boolean
  /** First prompt of its own turns ('' without text): its tab's title while unnamed; null before any. */
  prompt: string | null
  /** The side run's own accounts as its row stores them (null = the default): its turns run on them. */
  claude_account_id: string | null
  codex_account_id: string | null
}

interface SideChatSource {
  status: string
  engine: string
  role?: string | null
  conductor_run_id?: string | null
}

/** Why a session offers no side chat (Fork's codes, `run.fork.errors.*`); null = it does. Running is fine. */
export function sideChatBlockReason(run: SideChatSource): 'engine' | 'fork_worker' | 'not_started' | null {
  if (run.engine !== 'claude' && run.engine !== 'codex') return 'engine'
  if (run.role === 'worker' || run.conductor_run_id) return 'fork_worker'
  if (run.status === 'fetched') return 'not_started'
  return null
}

export function canSideChat(run: SideChatSource): boolean {
  return sideChatBlockReason(run) === null
}

/** Why a typed `/btw` cannot use the side chat here (message key); null = it can. */
export function sideChatAskBlock(run: SideChatSource | null | undefined, isSessionWindow: boolean): string | null {
  if (isSessionWindow) return 'run.sideChat.errors.popout'
  const reason = run ? sideChatBlockReason(run) : 'not_started'
  return reason ? `run.sideChat.errors.${reason}` : null
}

/**
 * What `/btw` does with its question once the panel is open or opening: `send`
 * it, `hold` it for the main turn's end (Codex opens then, and sends it), tell
 * the user the side chat is `busy` (a side turn, a send or a held message
 * already), or nothing because the open `failed` (the panel shows why).
 */
export function sideChatAskStep(s: {
  phase: string | null; hasSide: boolean; held: boolean; sending: boolean; sideRunning: boolean
}): 'send' | 'hold' | 'busy' | 'failed' {
  if (s.phase === null || s.phase === 'error') return 'failed'
  if (s.held || s.sending || s.sideRunning || s.phase === 'opening') return 'busy'
  return s.hasSide ? 'send' : 'hold'
}

/** Menu action (View ▸ Side Chat): rebindable in the keymap, no default shortcut. */
export const SIDE_CHAT_ACTION = 'view.sideChat'

/** The side chat's own picks (its panel's picker); '' = none, the side run keeps its own. */
export interface SideChatPicks {
  model: string
  /** The main session's model the seed moved away from, as it is turned off; '' = none. */
  offModel: string
  effort: string
  /** The account pick as a run row stores it: '' = the project / global default. */
  account: string
  style: string
  /** The permission mode the main composer shows; its own once the tab exists. */
  mode: string
}

/** The account pick of `engine` from a run's two account columns: '' = the project / global default. */
function engineAccount(engine: string, claude?: string | null, codex?: string | null): string {
  return (engine === 'codex' ? codex : claude)?.trim() || ''
}

/**
 * A new side chat starts on what the main composer shows when it opens, unsent
 * picks included: its model (the run's own while the selection is not ready),
 * the effort level its chip shows, the account of its engine, its style pick
 * and its permission mode as its chip resolves it (the run's pick, else the
 * project / global default).
 *
 * A model the project's list (`enabled`) turns off is not carried: the side
 * run is a fork that keeps it, so a turn without an explicit model would be
 * refused. The seed names the project's default for its account (`fallback`)
 * when that is on, else the first model on, and keeps the old one in `offModel`.
 */
export function sideChatSeed(
  main: {
    engine: string
    model: string
    runModel?: string | null
    effort: string
    claudeAccountId?: string | null
    codexAccountId?: string | null
    stylePick: string
    /** The run's mode pick; '' = none. */
    modePick: string
    /** The project / global default mode. */
    defaultMode: string
  },
  enabled?: EnabledModels | null,
  fallback?: (account: string) => string | null,
): SideChatPicks {
  const account = engineAccount(main.engine, main.claudeAccountId, main.codexAccountId)
  const wanted = main.model || main.runModel?.trim() || ''
  const off = !!enabled && isModelOff(main.engine, wanted, enabled)
  return {
    model: off ? replacementFor(main.engine, account, enabled, fallback) : wanted,
    offModel: off ? wanted : '',
    effort: main.effort,
    account,
    style: main.stylePick.trim(),
    mode: resolvePermissionMode(main.modePick, main.defaultMode),
  }
}

/** The default for `account` when it is on, else the first model on ('' = none is). */
function replacementFor(
  engine: string, account: string, enabled: EnabledModels, fallback?: (account: string) => string | null,
): string {
  const preferred = fallback?.(account)
  if (preferred && !isModelOff(engine, preferred, enabled)) return preferred
  return firstEnabled(engine === 'codex' ? 'codex' : 'claude', enabled)
}

/**
 * What a side turn resumes with. The side run is hidden from every run list, so
 * the panel cannot read what it stored: it sends what its picker shows, the
 * effort level included (a pick the model does not take falls back to
 * `defaultEffort`, as the picker shows it). No level at all, and a style on a
 * slash command, are left out.
 */
export function sideChatResumeArgs(
  st: SideChatPicks,
  levels: readonly EffortLevel[],
  defaultEffort: string,
  prompt: string,
): { permissionMode: string; model?: string; effort?: string; style?: string } {
  return {
    permissionMode: st.mode,
    model: st.model || undefined,
    effort: effectiveEffort(st.effort, levels, defaultEffort) || undefined,
    style: resumeStyleFor(prompt, st.style || undefined),
  }
}

/** Refusals of the side chat commands, each with its own message (`run.sideChat.errors.*`). */
export const SIDE_CHAT_ERRORS = [
  'run_active',
  'run_trashed',
  'engine',
  'fork_worker',
  'not_started',
  'no_log',
  'fork_point_unknown',
  'source_busy',
  'side_of_side',
  'not_side_chat',
] as const

/** The message key of a refusal; null for any other error (shown as is). */
export function sideChatErrorKey(error: unknown): string | null {
  const code = String(error)
  // A synced session the CLI went on with elsewhere: Fork's own message.
  if (code === CONTINUED_ELSEWHERE) return 'mirroredSession.continued.message'
  return (SIDE_CHAT_ERRORS as readonly string[]).includes(code) ? `run.sideChat.errors.${code}` : null
}

export interface SideChatStepState {
  /** The main session's engine. */
  engine: string
  mainRunning: boolean
  side: Pick<SideChat, 'status' | 'session_id'> | null
  /** A message waits to go to the side chat. */
  held: boolean
}

/**
 * What the panel does now: `open` the side chat, `wait` for the main turn to
 * end (Codex refuses to fork a thread that runs a turn), send the `held`
 * message, or nothing. A Codex side chat forks its thread at its first send,
 * so that send waits too while the main session runs.
 */
export function sideChatStep(s: SideChatStepState): 'open' | 'wait' | 'send-held' | 'none' {
  const codexBusy = s.engine === 'codex' && s.mainRunning
  if (!s.side) return codexBusy ? 'wait' : 'open'
  if (!s.held) return 'none'
  return codexBusy && !s.side.session_id ? 'wait' : 'send-held'
}

/** "Keep as session" waits while a message is held for the main turn: keeping now would drop it unsent. */
export function sideChatCanKeep(st: { held: unknown } | null | undefined): boolean {
  return !st || st.held == null
}

/**
 * Whether the panel sends now (the button and Enter alike): never while a side
 * turn runs, a send is in flight, or a message waits for the main turn (`held`:
 * a second one would replace it). Attachments alone (images, files, quotes) are a message.
 */
export function sideChatCanSend(p: {
  hasSide: boolean; text: string; attachments?: number; sending: boolean; sideRunning: boolean; held: boolean
}): boolean {
  return p.hasSide && (!!p.text.trim() || (p.attachments ?? 0) > 0) && !p.sending && !p.sideRunning && !p.held
}

/** The draft once a send settled: what was typed meanwhile, with the message back in front when it did not go out. */
export function draftAfterSend(sent: string, accepted: boolean, draftNow: string): string {
  if (accepted) return draftNow
  return draftNow.trim() ? `${sent}\n${draftNow}` : sent
}

/**
 * What a refused open does next. `source_busy` while the main turn runs waits
 * for its end (nothing finished to copy yet). With the main idle it is a Rewind
 * cutting the log for a few ms, and no turn end would wake a wait up: try once
 * more, then show the refusal.
 */
export function sideChatOpenFailure(error: unknown, mainRunning: boolean, retried: boolean): 'wait' | 'retry' | 'error' {
  if (String(error) !== 'source_busy') return 'error'
  if (mainRunning) return 'wait'
  return retried ? 'error' : 'retry'
}

/**
 * Coming back to a session: `fetch` the side chat the backend keeps (none known
 * here yet), reload the panel's `history`, `send-held` a message whose main turn
 * ended while another session was on screen, `open` one that waited for it, or
 * nothing. A side chat shown or hidden alike: this never shows a hidden panel.
 */
export function sideChatRestore(
  known: { side: Pick<SideChat, 'status' | 'session_id'> | null; phase: string; held: SideChatOutgoing | null } | undefined,
  engine: string,
  mainRunning: boolean,
): 'fetch' | 'history' | 'send-held' | 'open' | 'none' {
  if (!known) return 'fetch'
  if (known.side) {
    const held = known.held !== null
    return held && sideChatStep({ engine, mainRunning, side: known.side, held }) === 'send-held' ? 'send-held' : 'history'
  }
  return known.phase === 'wait' && !mainRunning ? 'open' : 'none'
}

/**
 * What a Side chat request does: the button toggles (`hide` a shown panel), the
 * menu (and /btw) never hides: it shows, focuses, or `retry`s an open that failed.
 */
export function sideChatOpenStep(
  known: { visible: boolean; side: unknown; phase: string } | undefined,
  from: 'button' | 'menu',
): 'begin' | 'show' | 'hide' | 'focus' | 'retry' {
  if (!known) return 'begin'
  if (!known.visible) return 'show'
  if (from === 'button') return 'hide'
  return !known.side && known.phase === 'error' ? 'retry' : 'focus'
}

/** Side chat run ids of every tab of every panel, shown or hidden: the dock, the tray and notifications skip them. */
export function sideChatIds(states: Iterable<{ tabs: readonly { side: Pick<SideChat, 'id'> | null }[] }>): Set<string> {
  return new Set([...states].flatMap((s) => s.tabs.flatMap((tab) => (tab.side ? [tab.side.id] : []))))
}

export type SideChatPhase = 'opening' | 'wait' | 'open' | 'error'

/** The element id of the active tab's log: the tab strip's `aria-controls`. */
export const SIDE_CHAT_TAB_PANEL_ID = 'side-chat-tab-panel'

/** The element id of tab `key` in the strip: the tab panel's `aria-labelledby`. */
export function sideChatTabId(key: string): string {
  return `side-chat-tab-${key}`
}

/** One tab of a main session's side chat panel: its side chat, with its own picks and mode. */
export interface SideChatTab extends SideChatPicks {
  /** Stable for the tab's life: the side chat id when restored, a fresh uuid while its fork is made. */
  key: string
  side: SideChat | null
  /** `opening`: the fork is being made; `wait`: until the main turn ends; `error`: `error` says why. */
  phase: SideChatPhase
  /**
   * A message (text, images, quotes) waiting for the main turn to end (a Codex
   * side chat not started yet). Memory only: an app restart loses it (accepted).
   */
  held: SideChatOutgoing | null
  error: string | null
  sending: boolean
}

/**
 * A tab on `picks`. One built from a listed side chat (restored
 * after a restart, or moved in by a session merge) keeps its side run's
 * account instead: its turns run on it, as the panel never sends one.
 */
export function newSideChatTab(key: string, picks: SideChatPicks, side: SideChat | null = null): SideChatTab {
  const { model, offModel, effort, style, mode } = picks
  const account = side ? engineAccount(side.engine, side.claude_account_id, side.codex_account_id) : picks.account
  return {
    key, side, phase: side ? 'open' : 'opening', mode, model, offModel, effort, account, style,
    held: null, error: null, sending: false,
  }
}

type Keyed = { key: string }

/** The tab `activeKey` names; null when none does. */
export function sideChatActiveTab<T extends Keyed>(tabs: readonly T[], activeKey: string | null): T | null {
  return tabs.find((tab) => tab.key === activeKey) ?? null
}

/** A new tab goes last and becomes the active one. */
export function addSideChatTab<T extends Keyed>(tabs: readonly T[], tab: T): { tabs: T[]; activeKey: string } {
  return { tabs: [...tabs, tab], activeKey: tab.key }
}

/**
 * Without tab `key`. Removing the active tab selects its right neighbour, or
 * its left one when it was last; none left gives null. Another tab's removal
 * keeps the selection.
 */
export function removeSideChatTab<T extends Keyed>(
  tabs: readonly T[], key: string, activeKey: string | null,
): { tabs: T[]; activeKey: string | null } {
  const at = tabs.findIndex((tab) => tab.key === key)
  if (at < 0) return { tabs: [...tabs], activeKey }
  const rest = tabs.filter((tab) => tab.key !== key)
  if (key !== activeKey) return { tabs: rest, activeKey }
  return { tabs: rest, activeKey: (rest[at] ?? rest[at - 1])?.key ?? null }
}

/** The selection once tab `key` is clicked: it, when it is still there. */
export function selectSideChatTab(tabs: readonly Keyed[], key: string, activeKey: string | null): string | null {
  return tabs.some((tab) => tab.key === key) ? key : activeKey
}

/** The tab ← (`-1`) or → (`1`) of tab `key`, wrapping around; null when `key` is not there. */
export function sideChatTabNeighbour(tabs: readonly Keyed[], key: string, step: 1 | -1): string | null {
  const at = tabs.findIndex((tab) => tab.key === key)
  if (at < 0) return null
  return tabs[(at + step + tabs.length) % tabs.length].key
}

type TitledTab = { side: { title?: string | null; prompt: string | null } | null; held: { prompt: string } | null }

/**
 * The tab's title: the user's name for its side chat, else its first prompt's
 * (or the held message's) words on one line (lib/sideChatPromptTitle); null
 * before any ("New side chat"). A held message is read as its send will keep
 * it, so sending it does not change the title.
 */
export function sideChatTabTitle(tab: TitledTab, fileLabels: readonly string[]): string | null {
  return sideChatDisplayTitle(tab.side?.title, null, fileLabels) ?? sideChatAutoTitle(tab, fileLabels)
}

/** The title the tab shows without a name (what a blank name goes back to); null = "New side chat". */
export function sideChatAutoTitle(tab: TitledTab, fileLabels: readonly string[]): string | null {
  return sideChatPromptTitle(tab.side?.prompt, fileLabels)
    ?? sideChatPromptTitle(tab.held && sideChatKeptPrompt(tab.held.prompt), fileLabels)
}

/** The rename field's first text: the side chat's name, else the title its tab shows ('' for none). */
export function sideChatNameDraft(tab: TitledTab, fileLabels: readonly string[]): string {
  return tab.side?.title ?? sideChatTabTitle(tab, fileLabels) ?? ''
}

/**
 * Whether saving `draft` changes what the tab shows: not when it is the name
 * already stored, nor, for an unnamed side chat, the title the tab already
 * shows (an untouched field must not freeze that title as a name).
 */
export function sideChatRenameChanges(tab: TitledTab, draft: string, fileLabels: readonly string[]): boolean {
  const name = sideChatNameInput(draft)
  const stored = tab.side?.title ?? null
  return name !== stored && !(stored === null && name === sideChatTabTitle(tab, fileLabels))
}

/** Whether the tab ran a turn, runs one, or holds a message for one: hiding the panel keeps it. */
export function sideChatTabHasTurn(
  tab: { side: { prompt: string | null } | null; held: SideChatOutgoing | null; sending: boolean },
  running: boolean,
): boolean {
  return running || tab.sending || tab.held !== null || (tab.side?.prompt ?? null) !== null
}

/**
 * X on the panel: the tabs with a turn stay, and so do those holding a typed
 * draft (`hasDraft`: hiding never throws text away); the others go. `archive` are those
 * gone with a side chat (it is archived, nobody would see it again); a tab
 * still opening, waiting or failed just goes (an open that returns later finds
 * no tab and archives its fork). The selection stays when its tab does, else
 * the last tab left.
 */
export function sideChatTabsOnHide<T extends SideChatTab>(
  tabs: readonly T[], activeKey: string | null, running: (tab: T) => boolean, hasDraft: (tab: T) => boolean,
): { tabs: T[]; activeKey: string | null; archive: T[] } {
  const kept = tabs.filter((tab) => sideChatTabHasTurn(tab, running(tab)) || hasDraft(tab))
  const archive = tabs.filter((tab) => tab.side && !kept.includes(tab))
  const active = kept.some((tab) => tab.key === activeKey) ? activeKey : kept[kept.length - 1]?.key ?? null
  return { tabs: kept, activeKey: active, archive }
}

/**
 * `tabs` with `gone` back where it stood in `order` (the tabs before a hide
 * whose archive of it failed): before the first tab that came after it there.
 * A tab made since sorts after every old one.
 */
export function sideChatTabBack<T extends Keyed>(tabs: readonly T[], gone: T, order: readonly Keyed[]): T[] {
  const rank = (key: string) => {
    const i = order.findIndex((tab) => tab.key === key)
    return i < 0 ? Infinity : i
  }
  const at = rank(gone.key)
  const next = tabs.findIndex((tab) => rank(tab.key) > at)
  return next < 0 ? [...tabs, gone] : [...tabs.slice(0, next), gone, ...tabs.slice(next)]
}

/**
 * What a tab's trash does: `confirm` (asks, then archives its side chat), or
 * `drop` for a tab without one (still opening, waiting, or failed): it just
 * goes, nothing to archive.
 */
export function sideChatTrashStep(tab: { side: unknown }): 'confirm' | 'drop' {
  return tab.side ? 'confirm' : 'drop'
}

/**
 * Whether a list of the open side chats may add tabs now: not while a tab's
 * fork is being made, as its side chat is listed before the tab knows its id
 * (it would show twice).
 */
export function sideChatCanRelist(tabs: readonly { phase: SideChatPhase }[]): boolean {
  return !tabs.some((tab) => tab.phase === 'opening')
}

/** New tabs, oldest first, for the listed side chats (`sides`) no tab shows: moved here by a session merge. */
export function sideChatMissingTabs(
  tabs: readonly { side: Pick<SideChat, 'id'> | null }[], sides: readonly SideChat[], picks: SideChatPicks,
): SideChatTab[] {
  const shown = new Set(tabs.flatMap((tab) => (tab.side ? [tab.side.id] : [])))
  return sides.filter((s) => !shown.has(s.id)).map((s) => newSideChatTab(s.id, picks, s))
}

/**
 * Whether "+" makes a tab now: not while a fork is being made, nor while an
 * empty tab waits for the main turn (a fast second click would fork twice, as
 * nothing else stops it).
 */
export function sideChatCanAddTab(tabs: readonly { phase: SideChatPhase; held: unknown }[]): boolean {
  return !tabs.some((tab) => tab.phase === 'opening' || (tab.phase === 'wait' && tab.held === null))
}

/** The tabs of a panel restored from the backend (oldest first), the newest one active. */
export function sideChatRestoredTabs(
  sides: readonly SideChat[], picks: SideChatPicks,
): { tabs: SideChatTab[]; activeKey: string | null } {
  const tabs = sides.map((s) => newSideChatTab(s.id, picks, s))
  return { tabs, activeKey: tabs[tabs.length - 1]?.key ?? null }
}

/**
 * A quote of the side chat's own message for its own composer (SE-50): an entry
 * quote of `sideRunId` with no `origin`; a prompt selection or no anchor is plain.
 */
export function sideChatOwnQuote(
  id: string,
  excerpt: string,
  sideRunId: string,
  anchor: { entryId?: string; block?: number; start: number; end: number } | null | undefined,
  note?: string,
): DraftQuote {
  const ref = anchor?.entryId ? { entryId: anchor.entryId, block: anchor.block ?? 0, start: anchor.start, end: anchor.end } : null
  return entryOrTextQuote(id, excerpt, sideRunId, ref, note)
}

/** A side chat answer brought back to the main composer: a quote of the side chat's message, marked as such. */
export function sideChatQuote(
  id: string,
  excerpt: string,
  sideRunId: string,
  anchor: { entryId?: string; block?: number; start: number; end: number } | null | undefined,
  note?: string,
): DraftQuote {
  return { ...sideChatOwnQuote(id, excerpt, sideRunId, anchor, note), origin: 'side_chat' }
}

/**
 * "Add to session" (SE-09): a tab's finished turns as one "Quote to main
 * session" card text, ≤ `limit` with `cutNote` at the end when cut; null when
 * no turn finished.
 */
export function sideChatDigestText(
  entries: readonly StreamEntry[],
  labels: DigestLabels,
  cutNote: string,
  limit = QUOTE_EXCERPT_MAX_CHARS,
): string | null {
  const note = `\n\n${cutNote}`
  const d = conversationDigest(entries, limit - note.length, labels)
  if (!d.turns) return null
  return d.truncated ? d.text + note : d.text
}

/** The panel's entries: the side chat's own log records, either engine. */
export function sideChatEntries(records: string[]): StreamEntry[] {
  return parseStreamLogWindow(records).entries
}

// Rows of the side chat's log the panel leaves out: the init banner, the info
// notes and session marks written again at every resume, and the context-lost
// marks (the panel's fixed warning says that instead), and the hooks-off
// notice (the session bar's chip says that). Other warnings, errors and the
// account-switch stop mark stay.
function isSideChatInternal(e: StreamEntry): boolean {
  if (e.kind === 'system') return true
  return e.kind === 'log' && (e.level === 'info' || isContextLostMark(e) || isHooksOffLog(e))
}

/** The entries the panel shows: its turns, without the internal rows. */
export function sideChatVisibleEntries(entries: StreamEntry[]): StreamEntry[] {
  return entries.filter((e) => !isSideChatInternal(e))
}

/**
 * Whether the panel shows its fixed no-conversation warning: nothing was
 * carried over at open, or the log (`entries`, before the panel's filter) says
 * the context was lost. The log is what survives a restart, where
 * `conversation` reads true again once a turn saved a session id.
 */
export function sideChatContextLost(conversation: boolean, entries: StreamEntry[]): boolean {
  return !conversation || entries.some(isContextLostMark)
}

/**
 * Whether hiding the panel (X, or its last tab closed or kept) hands focus to the
 * main composer (SE-44): the control that had it unmounts, so focus would drop to
 * <body>. Focus the user already moved elsewhere stays; the side chat window has
 * no main composer.
 */
export function sideChatHideReturnsFocus(
  active: Element | null,
  body: HTMLElement,
  panel: Pick<Node, 'contains'> | null,
  ownWindow: boolean,
): boolean {
  if (ownWindow) return false
  if (!active || active === body) return true
  return !!panel?.contains(active)
}
