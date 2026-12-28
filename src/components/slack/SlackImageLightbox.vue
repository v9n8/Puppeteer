<script setup lang="ts">
// Full-window viewer for the images of a thread: Esc closes, the ‹ / › buttons
// step through every downloaded image of the thread, and "Open with the default app" hands the
// file to the OS (open_slack_file) — or shows it in its folder when its extension is executable.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { convertFileSrc } from '@/lib/tauri'
import { revealItemInDir } from '@tauri-apps/plugin-opener'
import { ChevronLeft, ChevronRight, ExternalLink, FolderOpen, X } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { slackFileAction } from '@/lib/slackFileOpen'
import { formatSize } from '@/lib/formatSize'
import { trackDialogFocus } from '@/lib/dialogFocus'
import { openFocusTarget } from '@/lib/dialogTrap'
import { trapTab } from '@/lib/dialogTrapDom'
import { isTopModal, pushModal, removeModal } from '@/lib/modalStack'
import { backendErrorText } from '@/lib/backendError'
import { openSlackFile, type SlackFile } from '@/stores/slackThreads'

const props = defineProps<{
  /** Every downloaded image of the thread, in message order. */
  images: SlackFile[]
  /** The one on screen. */
  currentId: string
}>()

const emit = defineEmits<{ close: []; select: [fileId: string] }>()

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()

const index = computed(() => Math.max(0, props.images.findIndex((f) => f.id === props.currentId)))
const current = computed(() => props.images[index.value] ?? null)
const reveals = computed(() => !!current.value && slackFileAction(current.value) === 'reveal')

function step(delta: number) {
  const n = props.images.length
  if (n < 2) return
  emit('select', props.images[(index.value + delta + n) % n].id)
}

async function openDefault() {
  const f = current.value
  if (!f?.filePath) return
  try {
    if (slackFileAction(f) === 'open') await openSlackFile(f.id)
    else await revealItemInDir(f.filePath)
  } catch (e) {
    toastError(e, { fallback: t('slackThread.file.openFailed', { error: backendErrorText(e, t) }) })
  }
}

const panel = ref<HTMLElement | null>(null)
const lightboxId = Symbol('slack-lightbox')
// Mounted on open: on lib/modalStack before its first render, so it never shows a frame
// under an open dialog.
const zIndex = pushModal(lightboxId)
// Mounted on open and unmounted on close by its parent: focus goes back to the thumbnail
// that opened it (lib/dialogFocus). One symbol for lib/modalStack and the focus return,
// so lib/dialogFocus finds the lightbox as the top dialog.
const dialogFocus = trackDialogFocus(lightboxId, () => panel.value)

function onKey(e: KeyboardEvent) {
  if (e.key === 'Tab') {
    trapTab(e, { isTop: isTopModal(lightboxId), panel: panel.value })
    return
  }
  // A dialog opened over the lightbox (the command palette) keeps its own Esc and arrow keys.
  if (!isTopModal(lightboxId)) return
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    emit('close')
  } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
    e.preventDefault()
    e.stopPropagation()
    step(e.key === 'ArrowLeft' ? -1 : 1)
  }
}

// The thread's last image may go away while open (a refresh drops its file): close
// rather than stay on lib/modalStack with nothing on screen.
watch(current, (c) => {
  if (!c) emit('close')
})

// Capture phase, while on top: the window's own shortcuts must not see these keys meanwhile.
// Focus moves onto the lightbox, already rendered here.
onMounted(() => {
  window.addEventListener('keydown', onKey, true)
  dialogFocus.opened()
  openFocusTarget({ open: true, panel: panel.value, isTop: isTopModal(lightboxId), active: document.activeElement })?.focus()
})
onBeforeUnmount(() => {
  removeModal(lightboxId)
  window.removeEventListener('keydown', onKey, true)
  dialogFocus.closed()
})
</script>

<template>
  <div
    v-if="current"
    ref="panel"
    class="fixed inset-0 flex flex-col bg-black/85 outline-none"
    :style="{ zIndex }"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    :aria-label="current.title || current.name"
  >
    <div class="flex shrink-0 items-center gap-2 px-4 py-2 text-white/90">
      <span class="min-w-0 flex-1 truncate text-sm" :title="current.name">
        {{ current.title || current.name }}
        <span class="ml-2 text-xs text-white/60">
          {{ formatSize(current.size) }}<template v-if="images.length > 1"> · {{ index + 1 }}/{{ images.length }}</template>
        </span>
      </span>
      <Button variant="outline" size="xs" @click="openDefault">
        <FolderOpen v-if="reveals" class="h-3 w-3" />
        <ExternalLink v-else class="h-3 w-3" />
        {{ reveals ? t('slackThread.file.showInFolder') : t('slackThread.lightbox.openDefault') }}
      </Button>
      <button
        type="button"
        class="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-white/80 hover:bg-white/10 hover:text-white"
        :title="t('slackThread.lightbox.close')"
        :aria-label="t('slackThread.lightbox.close')"
        @click="emit('close')"
      >
        <X class="h-4 w-4" />
      </button>
    </div>

    <div class="relative isolate flex min-h-0 flex-1 items-center justify-center px-14 pb-6">
      <!-- The dark area around the image closes: a mouse shortcut whose keyboard
           equivalents are Esc and the X, so it stays out of the accessibility tree. -->
      <div aria-hidden="true" class="absolute inset-0 -z-10" @click="emit('close')" />
      <img
        :src="convertFileSrc(current.filePath!)"
        :alt="current.title || current.name"
        class="max-h-full max-w-full object-contain"
      >
      <template v-if="images.length > 1">
        <button
          type="button"
          class="absolute left-3 top-1/2 flex h-10 w-10 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full bg-white/10 text-white hover:bg-white/20"
          :title="t('slackThread.lightbox.prev')"
          :aria-label="t('slackThread.lightbox.prev')"
          @click="step(-1)"
        >
          <ChevronLeft class="h-5 w-5" />
        </button>
        <button
          type="button"
          class="absolute right-3 top-1/2 flex h-10 w-10 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full bg-white/10 text-white hover:bg-white/20"
          :title="t('slackThread.lightbox.next')"
          :aria-label="t('slackThread.lightbox.next')"
          @click="step(1)"
        >
          <ChevronRight class="h-5 w-5" />
        </button>
      </template>
    </div>
  </div>
</template>
