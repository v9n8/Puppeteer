/**
 * `/model` and `/effort` in the Controller composer. Pure (no Vue): the composer
 * asks what a typed draft or a palette pick does instead of being sent.
 *
 * Puppeteer sends the session's model and effort with every launch and resume,
 * so a change the CLI made alone would be undone without notice: neither command
 * is sent from here, on either engine. `/model` opens the run-settings popover on
 * its model select. The controller has no effort control (its scope stays narrow,
 * see SessionComposer.vue), so `/effort` only says where to change it.
 */
import { puppeteerOwnedSlash, typedOwnedSlashWins, type OwnedSlash } from '../lib/slashCommand.ts'

export interface OwnedSlashAction {
  cmd: OwnedSlash
  /** Open the run-settings popover on its model select. Effort has no control on the controller. */
  openSettings: boolean
  hintKey: 'controller.composer.slashModel' | 'controller.composer.slashModelRunning' | 'controller.composer.slashEffort'
}

/** What `text` (a typed draft, or `/${row}` for a palette pick) does instead of being sent; null = send it. */
export function composerOwnedSlash(text: string, running: boolean): OwnedSlashAction | null {
  const cmd = puppeteerOwnedSlash(text)
  if (cmd === 'effort') return { cmd, openSettings: false, hintKey: 'controller.composer.slashEffort' }
  if (cmd !== 'model') return null
  // Mid-turn the model select is locked: the popover still shows where it is.
  return { cmd, openSettings: true, hintKey: running ? 'controller.composer.slashModelRunning' : 'controller.composer.slashModel' }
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
