// The composer's slash-command palette: the session's command list, the query
// at the caret, and inserting a picked command in front of the prompt.
// Matching rules live in lib/slashPalette (shared with the Controller web).
// Split out of useRunComposer.
import { ref, computed, nextTick, type Ref } from 'vue'
import type { StreamEntry } from '@/lib/streamEvents'
import { insertSlashCommand, matchSlashCommands, slashQueryAt } from '@/lib/slashPalette'
import type { RunSessionCore } from './useRunSessionCore'

export interface ComposerSlashDeps {
  composerEl: Ref<HTMLTextAreaElement | null>
  followUpInput: Ref<string>
  historyEntries: Ref<StreamEntry[]>
}

export function useComposerSlash(core: RunSessionCore, deps: ComposerSlashDeps) {
  const { live, session, effectiveEngine } = core
  const { composerEl, followUpInput, historyEntries } = deps

  // Claude advertises commands on system.init. Prefer the live session's list;
  // when viewing a finished run from disk the live session is gone, so fall back
  // to the commands captured in the history.
  const slashCommands = computed(() => {
    const liveCmds = session.value?.slashCommands
    if (liveCmds && liveCmds.length) return liveCmds
    for (let i = historyEntries.value.length - 1; i >= 0; i--) {
      const e = historyEntries.value[i]
      if (e.kind === 'system' && e.slashCommands?.length) return e.slashCommands
    }
    // Brand-new session (no init event yet): fall back to the last commands this
    // engine advertised in any prior session.
    return live.cachedSlashCommands(effectiveEngine.value)
  })
  const slashOpen = ref(false)
  const slashQuery = ref('')
  const slashIndex = ref(0)
  const slashItems = computed(() => matchSlashCommands(slashCommands.value, slashQuery.value))

  // Read straight from the DOM element rather than the v-model ref: while an IME
  // (e.g. Vietnamese Telex) is composing, Vue defers updating `followUpInput`
  // until `compositionend`, so the ref is stale on every `input` event. The
  // element's own `.value` and caret are always current. Fall back to the ref
  // (caret at the end) pre-mount.
  function textAndCaret(): { text: string; caret: number } {
    const el = composerEl.value
    const text = el?.value ?? followUpInput.value
    return { text, caret: el?.selectionStart ?? text.length }
  }

  // Open the palette while a `/command` token runs from the composer's start to the caret.
  function detectSlash() {
    const { text, caret } = textAndCaret()
    const q = slashQueryAt(text, caret)
    if (q === null || !slashCommands.value.length) { slashOpen.value = false; return }
    slashQuery.value = q
    slashIndex.value = 0
    slashOpen.value = true
  }

  function selectSlash(cmd: string) {
    const { text, caret } = textAndCaret()
    const next = insertSlashCommand(text, caret, cmd)
    followUpInput.value = next.text
    slashOpen.value = false
    nextTick(() => {
      const el = composerEl.value
      if (el) { el.focus(); el.setSelectionRange(next.caret, next.caret) }
    })
  }

  return { slashOpen, slashIndex, slashItems, detectSlash, selectSlash }
}
