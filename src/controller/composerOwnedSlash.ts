/**
 * `/model` and `/effort` in the Controller composer. Pure (no Vue): the composer
 * asks what a typed draft or a palette pick does instead of being sent.
 *
 * Puppeteer sends the session's model and effort with every launch and resume,
 * so a change the CLI made alone would be undone without notice: neither command
 * is sent from here, on either engine. `/model` opens the run-settings popover on
 * its model select. The controller sets effort only for a new session
 * (draftEffort.ts): there `/effort` opens the popover on the Effort select; in a
 * started run it only says where to change it.
 *
 * On a Codex run `/init`, `/clear` and `/usage` are stopped too, like the desktop:
 * sent, an idle run would be resumed only for the sidecar to say Codex has none.
 */
import { codexUnsupportedSlash, puppeteerOwnedSlash, typedOwnedSlashWins } from '../lib/slashCommand.ts'
import { visibleSlashCommands } from '../lib/cliSlashHidden.ts'

export interface OwnedSlashAction {
  /** The command name without `/`: `model`, `effort`, or a Codex-missing `init` / `clear` / `usage`. */
  cmd: string
  /** Open the run-settings popover (on `focus`, default the model select). */
  openSettings: boolean
  /** A new session's `/effort`: focus its Effort select instead. */
  focus?: 'effort'
  /** Keep the draft: nothing opens to replace a command the engine lacks (desktop: useComposerQueue.ts). */
  keepDraft?: true
  hintKey: 'controller.composer.slashModel' | 'controller.composer.slashModelRunning' | 'controller.composer.slashEffort'
    | 'controller.composer.slashEffortDraft' | 'run.codexSlashUnsupported'
}

/**
 * What `text` (a typed draft, or `/${row}` for a palette pick) does instead of being sent; null = send it.
 * `effortSelect`: the session shows an Effort select (a new session whose model takes effort).
 */
export function composerOwnedSlash(text: string, running: boolean, engine = '', effortSelect = false): OwnedSlashAction | null {
  const cmd = puppeteerOwnedSlash(text)
  if (cmd === 'effort') {
    return effortSelect
      ? { cmd, openSettings: true, focus: 'effort', hintKey: 'controller.composer.slashEffortDraft' }
      : { cmd, openSettings: false, hintKey: 'controller.composer.slashEffort' }
  }
  // Mid-turn the model select is locked: the popover still shows where it is.
  if (cmd === 'model') return { cmd, openSettings: true, hintKey: running ? 'controller.composer.slashModelRunning' : 'controller.composer.slashModel' }
  const missing = codexUnsupportedSlash(engine, text)
  return missing ? { cmd: missing, openSettings: false, keepDraft: true, hintKey: 'run.codexSlashUnsupported' } : null
}

/**
 * The names the controller palette offers: the desktop's Claude denylist (the
 * controller has no disk scan, so no name is exempt), and on Codex no command it
 * cannot run (the Host's list before a run's first init offers `clear`).
 */
export function paletteSlashNames(names: readonly string[], engine: string): string[] {
  const shown = visibleSlashCommands(names, engine, new Set())
  return engine === 'codex' ? shown.filter((n) => !codexUnsupportedSlash(engine, `/${n}`)) : shown
}

/**
 * Palette Enter / Tab: 'pick' the highlighted row, unless the draft is a typed
 * `/model` or `/effort` and another row is highlighted (Codex lists neither, so
 * a skill such as `skill:effort` fuzzy-matches). Then Tab only 'close's the
 * palette and Enter 'pass'es on to the send path, which stops the command;
 * Shift+Enter keeps its newline there.
 */
export function paletteKeyAction(key: 'Enter' | 'Tab', draft: string, highlighted: string): 'pick' | 'close' | 'pass' {
  if (!typedOwnedSlashWins(draft, highlighted)) return 'pick'
  return key === 'Tab' ? 'close' : 'pass'
}
