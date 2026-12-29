// The composer's keys: slash / @-mention menu navigation, Enter to send (or
// queue while a turn runs), Shift+Enter for a newline, and Cmd/Ctrl+Enter to
// send and then open the next unread session. Split out of useRunComposer,
// which hands in the menus and the send / queue actions.
import { computed, type ComputedRef } from 'vue'
import { isImeKey } from '@/lib/imeKey'
import { IS_MAC } from '@/lib/appMenu'
import { composerEnterAction, sendAndNextOn, sendNextStep } from '@/lib/composerKeys'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useNextUnread } from '@/composables/useNextUnread'
import type { RunSessionCore } from './useRunSessionCore'
import type { useComposerSlash } from './useComposerSlash'
import type { useComposerMention } from './useComposerMention'
import type { useComposerAttachments } from './useComposerAttachments'

type Slash = ReturnType<typeof useComposerSlash>
type Mention = ReturnType<typeof useComposerMention>

export interface ComposerKeysDeps {
  pasteAsFile: ReturnType<typeof useComposerAttachments>['pasteAsFile']
  slashOpen: Slash['slashOpen']
  slashItems: Slash['slashItems']
  slashIndex: Slash['slashIndex']
  selectSlash: Slash['selectSlash']
  mentionOpen: Mention['mentionOpen']
  mentionItems: Mention['mentionItems']
  mentionIndex: Mention['mentionIndex']
  selectMention: Mention['selectMention']
  mentionRefs: Mention['mentionRefs']
  /** Enter queues: a turn runs, or background subagents outlive it (BG-05). */
  turnBusy: ComputedRef<boolean>
  editingMessage: ComputedRef<unknown>
  /** True once the draft is accepted for the queue. */
  handleQueue: () => boolean | undefined
  /** True once the message is sent. */
  handleSendFollowUp: () => Promise<boolean | undefined>
}

export function useComposerKeys(core: RunSessionCore, deps: ComposerKeysDeps) {
  const { t, toast, currentRunId, projectId, isSessionWindow } = core
  const {
    pasteAsFile, slashOpen, slashItems, slashIndex, selectSlash, mentionOpen, mentionItems, mentionIndex,
    selectMention, mentionRefs, turnBusy, editingMessage, handleQueue, handleSendFollowUp,
  } = deps
  const appSettings = useAppSettingsStore()
  const { openSession, nextUnread } = useNextUnread()

  /** Cmd/Ctrl+Enter opens the next unread session (setting on, not in a pop-out). */
  const sendAndNext = computed(() => sendAndNextOn(appSettings.settings?.keymap_send_and_next) && !isSessionWindow)

  function onComposerKeydown(e: KeyboardEvent) {
    if (isImeKey(e)) return // let the input method confirm its text
    if (pasteAsFile.onShortcut(e)) return
    if (slashOpen.value && slashItems.value.length) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        slashIndex.value = (slashIndex.value + 1) % slashItems.value.length
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        slashIndex.value = (slashIndex.value - 1 + slashItems.value.length) % slashItems.value.length
        return
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        // Not taken (a typed `/model` or `/effort`, see selectSlash): Enter sends it
        // below, Shift+Enter keeps its newline.
        if (selectSlash(slashItems.value[slashIndex.value], true) || e.key === 'Tab') {
          e.preventDefault()
          return
        }
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        slashOpen.value = false
        return
      }
    }
    if (mentionOpen.value && mentionItems.value.length) {
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        mentionIndex.value = (mentionIndex.value + 1) % mentionItems.value.length
        return
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        mentionIndex.value = (mentionIndex.value - 1 + mentionItems.value.length) % mentionItems.value.length
        return
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault()
        selectMention(mentionItems.value[mentionIndex.value])
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        mentionOpen.value = false
        return
      }
    }
    // The `#` popup with no rows still shows why (PR Inbox off, nothing cached).
    if (e.key === 'Escape' && mentionOpen.value && mentionRefs.popup.value) {
      e.preventDefault()
      mentionOpen.value = false
      return
    }
    // Enter (no Shift) sends, or queues while a turn runs; Shift+Enter inserts a newline.
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      if (e.repeat) return // a held Enter sends once
      const opts = { isMac: IS_MAC, sendAndNext: sendAndNext.value, isSessionWindow }
      if (composerEnterAction(e, opts) === 'sendAndNext') void sendThenNext()
      else if (turnBusy.value && !editingMessage.value) handleQueue()
      else handleSendFollowUp()
    }
  }

  // Send (or queue) as Enter does, then open the next unread session with a
  // toast whose "Back" returns here. An edit-and-resend reports no success
  // (its rewind may be refused), so it never switches.
  async function sendThenNext() {
    const from = currentRunId.value
    const fromProject = projectId.value
    if (!from) return
    const delivered = turnBusy.value && !editingMessage.value ? !!handleQueue() : !!(await handleSendFollowUp())
    const next = nextUnread()
    const step = sendNextStep({ delivered, sameRun: currentRunId.value === from, hasNext: !!next })
    if (step === 'stay' || !next) {
      if (step === 'noUnread') toast.info(t('palette.noUnread'))
      return
    }
    // A route guard that kept this page opened nothing: no "switched" toast.
    if (!(await openSession(next.id, next.projectId))) return
    toast.success(t('run.sendNext.switched', { title: next.title }), 6000, {
      label: t('run.sendNext.back'),
      run: () => void openSession(from, fromProject),
    })
  }

  return { onComposerKeydown, sendAndNext }
}
