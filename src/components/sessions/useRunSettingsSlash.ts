// `/model` and `/effort` open Puppeteer's Run options instead of reaching the
// engine (lib/slashCommand puppeteerOwnedSlash). A typed command (useComposerQueue
// refusedSlash) and a palette pick (useComposerSlash selectSlash) both call
// openForSlash; RunComposer answers the request, since only it knows whether the
// chips fold and holds the teleported panel. Split out of useRunComposer, which
// is over its size cap and only wires this in.
import { nextTick, shallowRef, watch, type Ref } from 'vue'
import { ownedSlashTarget, type OwnedSlash } from '@/lib/slashCommand'
import { focusIfLost } from '@/lib/focusReturn'
import type { RunSessionCore } from './useRunSessionCore'

export interface RunSettingsSlashRequest {
  cmd: OwnedSlash
}

export function useRunSettingsSlash(core: RunSessionCore, effortLevelsNow: Readonly<Ref<readonly unknown[]>>) {
  const { t, toast } = core
  // A new object per request, so a second `/model` in a row still reaches the watcher.
  const runSettingsSlash = shallowRef<RunSettingsSlashRequest | null>(null)

  function openForSlash(cmd: OwnedSlash) {
    const noEffort = cmd === 'effort' && !effortLevelsNow.value.length
    toast.info(noEffort ? t('run.slashNoEffort') : t('run.slashRunSettings', { cmd }))
    runSettingsSlash.value = { cmd }
  }

  return { runSettingsSlash, openForSlash }
}

export interface RunSettingsSlashTargets {
  open: Ref<boolean>
  compact: Readonly<Ref<boolean>>
  effortLevels: Readonly<Ref<readonly unknown[]>>
  /** The teleported Run options panel (useRunSettingsPanel). */
  panel: Readonly<Ref<HTMLElement | null>>
  /** This composer's root, which holds the chips: split view and pop-outs never cross. */
  root: Readonly<Ref<HTMLElement | null>>
  /** The composer's textarea: focus comes back here when a menu a command opened closes. */
  composer: Readonly<Ref<HTMLTextAreaElement | null>>
}

/** Opens Run options (or the effort chip) on each request and focuses the control the command names. */
export function watchRunSettingsSlash(request: Readonly<Ref<RunSettingsSlashRequest | null>>, targets: RunSettingsSlashTargets) {
  const { open, compact, effortLevels, panel, root, composer } = targets
  // Run options is open because of a command, so focus is inside the panel.
  let openedBySlash = false

  // AppSelect has no focus API: its root div takes the data attribute and its
  // first child is the trigger button (the chips style it the same way).
  async function land(cmd: OwnedSlash) {
    const { control, inMenu } = ownedSlashTarget(cmd, compact.value, effortLevels.value.length > 0)
    if (inMenu) {
      openedBySlash = true
      open.value = true
      await nextTick()
    }
    const trigger = (inMenu ? panel.value : root.value)
      ?.querySelector<HTMLButtonElement>(`[data-run-settings-slash="${control}"] > button`)
    trigger?.focus()
    // Outside the menu the effort chip is the menu: open its list.
    if (!inMenu) trigger?.click()
  }

  watch(request, (req) => {
    if (!req) return
    // A palette pick is a mousedown, and Vue runs this before the event reaches
    // `document`, where onRunSettingsPointerDown and AppSelect's click-outside
    // would close what opens here. A task after the event avoids both.
    setTimeout(() => { void land(req.cmd) })
  })

  // Closing unmounts the panel with focus inside it, so focus falls to <body>
  // (Esc included): give it back to the composer unless it moved on.
  watch(open, (isOpen) => {
    if (isOpen || !openedBySlash) return
    openedBySlash = false
    focusIfLost(() => composer.value)
  })
}
