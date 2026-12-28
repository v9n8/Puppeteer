// The parts of the run log that only the desktop app can show: they read run
// files, Tauri events or desktop stores. StreamLog and its children also render
// in the phone controller (a plain web page without Tauri or Pinia), so they
// take these parts from the app instead of importing them: src/main.ts provides
// them (streamLogDesktopParts.ts), the controller provides nothing.
import { inject, type Component, type Directive, type InjectionKey } from 'vue'
import type { SentRunRef } from '@/lib/sentPromptRefs'

/** What the run log tells the Render buttons of an answer's ```html blocks. */
export interface InlineHtmlBinding {
  runId?: string | null
  /** The answer still grows: no button yet. */
  live?: boolean
}

export interface StreamLogDesktop {
  /** Right-click menu on file links (props `projectPath`, `target`). */
  FileLinkMenu: Component
  /** Live output of a running Bash tool (props `runId`, `toolUseId`). */
  BashLiveOutput: Component
  /** Worker result cards with their buttons, diff, merge, rating and edit counts. */
  WorkerResultCards: Component
  /** The fullscreen message / whole-turn view (props `open`, `title`, `sources`, `owner`, `turn`;
   *  scoped slot `log`: `FullscreenLogProps` of sessions/useFullscreenTools.ts). Its ⌘F bar and
   *  the steps state are desktop-only. */
  MessageFullscreen: Component
  /** "Open Accounts" of a not-signed-in turn failure: opens Settings › Engines. */
  OpenAccountsButton: Component
  /** The run's log path, which tool-result images saved in the run folder sit beside. */
  runLogPath(runId: string): Promise<string | null>
  /** A local file as a URL the webview can load. */
  fileSrc(path: string): string
  /** Render buttons for an answer's ```html blocks (components/inlineHtml). */
  inlineHtml: Directive<HTMLElement, InlineHtmlBinding>
  /** Show a session or side chat a sent prompt references (SE-48, lib/sentRunRefOpen). */
  openRunRef(ref: SentRunRef, fromRunId: string | null): void
}

export const STREAM_LOG_DESKTOP: InjectionKey<StreamLogDesktop> = Symbol('streamLogDesktop')

/** The desktop parts, or null in the phone controller. */
export function useStreamLogDesktop(): StreamLogDesktop | null {
  return inject(STREAM_LOG_DESKTOP, null)
}
