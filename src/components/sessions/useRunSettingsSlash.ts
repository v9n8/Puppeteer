// `/model` and `/effort` open Puppeteer's model picker instead of reaching the
// engine (lib/slashCommand puppeteerOwnedSlash). A typed command (useComposerQueue
// refusedSlash) and a palette pick (useComposerSlash selectSlash) both call
// openForSlash; the composer answers the request, since it holds the picker
// (useComposerModelPicker). Split out of useRunComposer, which is over its size
// cap and only wires this in.
import { shallowRef, watch, type Ref } from 'vue'
import { ownedSlashTarget, type OwnedSlash } from '@/lib/slashCommand'
import { focusIfLost } from '@/lib/focusReturn'
import type { PickerClosed, PickerSection } from '@/lib/modelPicker'
import type { RunSessionCore } from './useRunSessionCore'

export interface RunSettingsSlashRequest {
  cmd: OwnedSlash
}

export function useRunSettingsSlash(core: RunSessionCore, effortLevelsNow: Readonly<Ref<readonly unknown[]>>) {
  const { t, toast, selection } = core
  // A new object per request, so a second `/model` in a row still reaches the watcher.
  const runSettingsSlash = shallowRef<RunSettingsSlashRequest | null>(null)

  // False while the session still loads: the picker is disabled and would not
  // open, so nothing is said and the caller keeps the typed command.
  function openForSlash(cmd: OwnedSlash): boolean {
    if (!selection.value) return false
    const noEffort = cmd === 'effort' && !effortLevelsNow.value.length
    toast.info(noEffort ? t('run.slashNoEffort') : t('run.slashRunSettings', { cmd }))
    runSettingsSlash.value = { cmd }
    return true
  }

  return { runSettingsSlash, openForSlash }
}

export interface RunSettingsSlashTargets {
  /** The composer's model picker (modelPicker/ComposerModelPicker). */
  picker: Readonly<Ref<{ open: (section: PickerSection) => unknown } | null>>
  effortLevels: Readonly<Ref<readonly unknown[]>>
  /** The composer's textarea: focus comes back here when a picker a command opened closes. */
  composer: Readonly<Ref<HTMLTextAreaElement | null>>
}

/** Opens the model picker on the part each request names; returns the picker's `closed` handler. */
export function watchRunSettingsSlash(request: Readonly<Ref<RunSettingsSlashRequest | null>>, targets: RunSettingsSlashTargets) {
  const { picker, effortLevels, composer } = targets

  watch(request, (req) => {
    if (!req) return
    // A palette pick is a mousedown, and Vue runs this before the event reaches
    // `document`, where the picker's outside-press listener would close what
    // opens here. A task after the event avoids it.
    setTimeout(() => { picker.value?.open(ownedSlashTarget(req.cmd, effortLevels.value.length > 0)) })
  })

  // Opened by a command, the picker drops focus as it closes (focus was inside
  // it): give it back to the composer unless it moved on. Opened by its own
  // button, the picker gives focus back itself.
  return function onPickerClosed(e: PickerClosed) {
    if (e.via === 'api') focusIfLost(() => composer.value)
  }
}
