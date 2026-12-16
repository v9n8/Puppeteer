<script setup lang="ts">
// THE capture window — "New note" (opened via lib/itemWindow,
// `?itemWindow=1&mode=create&…`): QuickCaptureForm. Cancel (or Esc) and a
// successful save both close it and clear the draft; Cancel asks first when
// there is text to lose.
//
// Reading and editing an existing note happen on the Notes screen
// (lib/secretNotesWindow). This window saves straight to the shared SQLite DB
// through the Pinia stores, then broadcasts ITEM_CHANGED so those windows (other
// webviews, with their own store copies) refetch.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { closeThisWindow } from '@/lib/windowClose'
import { StickyNote } from 'lucide-vue-next'
import { Button, ConfirmModal, ToastHost } from '@/components/ui'
import WindowPinButton from '@/components/WindowPinButton.vue'
import QuickCaptureForm from '@/components/QuickCaptureForm.vue'
import { useQuickCapture } from '@/composables/useQuickCapture'
import { useConfirm } from '@/composables/useConfirm'
import { useFloatingWindow } from '@/composables/useFloatingWindow'
import {
  ITEM_CHANGED,
  ITEM_WINDOW_PREFILL,
  ITEM_WINDOW_PREFILL_ACK,
  ITEM_WINDOW_READY,
  ITEM_WINDOW_SET_CONTEXT,
  type ItemContext,
  type ItemPrefillRequest,
} from '@/lib/itemWindow'
import { prefillAnswer, type PrefillAck } from '@/lib/itemPrefillAck'
import { refreshTray } from '@/lib/tray'
import { useFeaturesStore } from '@/stores/features'

const { t } = useI18n()
// This is its own webview, so it gets its own copy of the capture state.
const { openCapture, setContext, adoptDraft, clearDraft } = useQuickCapture()
const { confirm } = useConfirm()
// Floats above other apps while focused; pin to keep it on top deliberately.
const { pinned, togglePin } = useFloatingWindow()

const params = new URLSearchParams(window.location.search)

const formRef = ref<InstanceType<typeof QuickCaptureForm> | null>(null)

let unlisten: UnlistenFn[] = []

// The OS window title doubles as this window's row label in the menu-bar
// switcher (lib/tray.ts).
const windowTitle = computed(() => t('item.newNote'))
watch(
  windowTitle,
  async (title) => {
    document.title = title
    // Setting document.title alone does NOT update the OS window title in Tauri,
    // and the menu-bar switcher reads the OS title (lib/tray.ts).
    try {
      await getCurrentWindow().setTitle(title)
    } catch {
      /* outside the Tauri shell */
    }
    void refreshTray()
  },
  { immediate: true },
)

// Notes off: a "turned off" notice instead of the form.
const features = useFeaturesStore()
const allOff = computed(() => features.loaded && !features.allows('item.note'))

// Long enough to read the "Note saved" toast before the window goes with it.
const CLOSE_AFTER_SAVE_MS = 700

// Set once a save went through: the window is about to close and clear the
// draft, so the form stops taking input rather than drop what is typed.
const closing = ref(false)
let closeTimer: number | undefined
// Set once close() is on its way (unlike `closing`, no prefill can undo it): a prefill
// arriving now is answered "closing" so the opener sends it to a fresh window.
let closingForGood = false

function closeWindow() {
  // Before the draft goes: a prefill handled from here on would be lost with the window.
  closingForGood = true
  // Cancel during the wait after a save closes now: the timer must not close (and clear) again.
  window.clearTimeout(closeTimer)
  clearDraft()
  closeThisWindow().catch((e) => {
    // Still open (outside the Tauri shell): give the form back instead of leaving it inert,
    // and take prefills again.
    closingForGood = false
    closing.value = false
    console.warn('[item-window] closing the window failed', e)
  })
}

async function cancel() {
  if (formRef.value?.saving) return
  if (formRef.value?.canSubmit) {
    const discard = await confirm({
      message: t('item.capture.discardPrompt'),
      cancelLabel: t('item.capture.keepWriting'),
      confirmLabel: t('item.confirm.discard'),
    })
    if (!discard) return
  }
  closeWindow()
}

function onSaved() {
  closing.value = true
  // Close once the other windows have been told to refetch, unless a prefill came
  // in meanwhile and kept the window open.
  emit(ITEM_CHANGED, { kind: 'note' })
    .catch((e) => console.warn('[item-window] announcing the saved note failed', e))
    .finally(() => {
      if (closing.value) closeTimer = window.setTimeout(closeWindow, CLOSE_AFTER_SAVE_MS)
    })
}

/** A new capture arrived while the saved one was closing: stay open for it. */
function cancelClose() {
  closing.value = false
  window.clearTimeout(closeTimer)
}

onMounted(async () => {
  // Adopt the context this window was opened with (project / run being worked on).
  openCapture({
    context: { projectId: params.get('projectId'), runId: params.get('runId') },
  })

  // Reopening focuses this window and re-points the capture context. The
  // draft itself is left alone.
  unlisten.push(
    await listen<ItemContext>(ITEM_WINDOW_SET_CONTEXT, (e) => {
      const payload = e.payload
      if (!payload) return
      setContext({ projectId: payload.projectId ?? null, runId: payload.runId ?? null })
    }),
    // A capture started elsewhere ("save this selection as a note"), or a plain
    // reopen (no text). It only fills fields still empty here, so it can't clobber
    // what's being typed; filled fields still count as taken ("accepted"), only
    // closing hands it back.
    await listen<ItemPrefillRequest>(ITEM_WINDOW_PREFILL, (e) => {
      const prefill = e.payload
      if (!prefill) return
      const answer = prefillAnswer(closingForGood)
      if (prefill.requestId) {
        const ack: PrefillAck = { requestId: prefill.requestId, answer }
        emit(ITEM_WINDOW_PREFILL_ACK, ack).catch((err) => console.warn('[item-window] answering a prefill failed', err))
      }
      if (answer === 'closing') return
      const adopted = adoptDraft({ noteTitle: prefill.title, noteContent: prefill.content })
      // Asked for again while closing after a save: closing would clear the draft (and
      // this text with it), or leave a plain reopen with no window.
      const reopened = closing.value
      if (reopened) cancelClose()
      if (adopted.length || reopened) nextTick(() => formRef.value?.focus())
    }),
  )

  // Only now is it safe for the opener to send a prefill (events aren't buffered).
  await emit(ITEM_WINDOW_READY, {})
})

onBeforeUnmount(() => {
  unlisten.forEach((off) => off())
  unlisten = []
})
</script>

<template>
  <div
    v-if="allOff"
    class="flex h-screen w-screen flex-col items-center justify-center gap-2 bg-background p-6 text-center text-foreground"
  >
    <p class="text-sm font-semibold">{{ t('features.disabled.title') }}</p>
    <p class="text-xs text-muted-foreground">{{ t('features.disabled.body') }}</p>
  </div>
  <div v-else class="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
    <div class="flex min-h-0 flex-1 flex-col overflow-auto px-4 py-3">
      <div class="mb-3 flex items-center gap-1">
        <span class="inline-flex h-8 items-center gap-1.5 rounded-sm bg-accent px-2.5 py-0 text-xs font-medium text-foreground">
          <StickyNote class="h-3.5 w-3.5" />
          {{ t('item.tabNote') }}
        </span>

        <!-- Pin: keep the capture window above other apps even when unfocused. -->
        <WindowPinButton class="ml-auto" :pinned="pinned" @toggle="togglePin" />
      </div>

      <QuickCaptureForm ref="formRef" :inert="closing" @saved="onSaved" @dismiss="cancel" />
    </div>

    <!-- Submit bar: the shortcut on the left, Cancel and the capture form's submit on the right. -->
    <div class="flex shrink-0 items-center gap-2 border-t border-border bg-card px-3 py-2.5">
      <span class="mr-auto text-2xs text-muted-foreground">⌘/Ctrl + Enter</span>
      <Button variant="outline" size="sm" :disabled="formRef?.saving" @click="cancel">
        {{ t('common.cancel') }}
      </Button>
      <Button
        variant="primary"
        size="sm"
        :disabled="!formRef?.canSubmit || formRef?.saving"
        @click="formRef?.submit()"
      >
        {{ t('item.saveNote') }}
      </Button>
    </div>

    <!-- The pop-out doesn't mount the main app's dialog/toast hosts. -->
    <ConfirmModal />
    <ToastHost />
  </div>
</template>
