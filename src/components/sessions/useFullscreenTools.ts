// Find and the steps toggle of the fullscreen views (MessageFullscreen.vue).
// The whole-turn view folds its steps like the session log, but its toggle is
// its own: a click here never changes what the log shows. It starts from the
// log's last "expand / fold all" choice, applied once per opening like that
// one-off command. The nested log gets the open ⌘F query so a folded step that
// holds a match opens (as in RunLogPane). The store and the find area are
// passed in, so this runs under `node --test` with plain refs.
import { computed, ref, watch } from 'vue'
import { isImeKey } from '@/lib/imeKey'
import type { PageFind } from '@/composables/usePageFind'
import type { StepsCommand } from '@/stores/uiLayout'

/** StreamLog props of the nested whole-turn log. */
export interface FullscreenLogProps {
  groupSteps: boolean
  stepsCommand: StepsCommand
  findQuery: string
  findCaseSensitive: boolean
}

export function useFullscreenTools(o: {
  open: () => boolean
  turn: () => boolean
  /** The session log's steps choice; read, never written. */
  initialStepsOpen: () => boolean
  find: Pick<PageFind, 'open' | 'query' | 'caseSensitive' | 'closeFind' | 'refreshKeep'>
}) {
  const steps = ref<StepsCommand>({ open: false, seq: 0 })

  // StreamLog applies a command only when `seq` changes, so the first one must
  // come after the nested log has mounted: a post-flush watcher runs after the
  // render that opened the dialog.
  watch(
    () => o.open() && o.turn(),
    (on) => {
      if (on) steps.value = { open: o.initialStepsOpen(), seq: steps.value.seq + 1 }
    },
    { flush: 'post' },
  )
  // Highlights of a closed dialog would linger in the shared registry.
  watch(o.open, (open) => {
    if (!open) o.find.closeFind()
  })

  function toggleSteps() {
    steps.value = { open: !steps.value.open, seq: steps.value.seq + 1 }
    // Steps opened or folded under the current ranges.
    o.find.refreshKeep()
  }

  const nestedLog = computed<FullscreenLogProps>(() => ({
    groupSteps: true,
    stepsCommand: steps.value,
    findQuery: o.find.open.value ? o.find.query.value : '',
    findCaseSensitive: o.find.caseSensitive.value,
  }))

  // Modal closes on a window keydown: stopping the Esc that closes find keeps the
  // dialog open, and the next Esc closes it. IME Esc is left to the input method.
  function onEscape(e: KeyboardEvent) {
    if (e.key !== 'Escape' || isImeKey(e) || !o.find.open.value) return
    e.stopPropagation()
    o.find.closeFind()
  }

  return { steps, toggleSteps, nestedLog, onEscape }
}
