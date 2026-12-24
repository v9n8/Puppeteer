<script setup lang="ts">
// The images attached to a sent prompt (RT-24): thumbnails in the bubble, and a
// full-window viewer on click, after SlackImageLightbox: Esc or a click on the
// backdrop closes it, ‹ / › (and the arrow keys) step through the images.
import { nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronLeft, ChevronRight, X } from 'lucide-vue-next'
import type { ImageAttachment } from '@/lib/streamEvents'
import { imageDataUrl, stepImageIndex } from '@/lib/promptImages'
import { trackDialogFocus } from '@/lib/dialogFocus'
import { openFocusTarget } from '@/lib/dialogTrap'
import { trapTab } from '@/lib/dialogTrapDom'
import { isTopModal, pushModal, removeModal } from '@/lib/modalStack'

const props = defineProps<{ images: ImageAttachment[] }>()

const { t } = useI18n()

/** The image on screen, or null while the viewer is shut. */
const shown = ref<number | null>(null)
const viewer = ref<HTMLElement | null>(null)
const viewerId = Symbol('prompt-images')
const zIndex = ref(50)
// Focus goes back to the thumbnail that opened the viewer (lib/dialogFocus); stepping
// through the images is not a close. One symbol for lib/modalStack and the focus
// return, so lib/dialogFocus finds the viewer as the top dialog.
const dialogFocus = trackDialogFocus(viewerId, () => viewer.value)

function open(i: number) {
  shown.value = i
}

function close() {
  shown.value = null
}

function step(delta: number) {
  if (shown.value === null || props.images.length < 2) return
  shown.value = stepImageIndex(shown.value, delta, props.images.length)
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Tab') {
    trapTab(e, { isTop: isTopModal(viewerId), panel: viewer.value })
    return
  }
  // A dialog opened over the viewer (the command palette) keeps its own Esc and arrow keys.
  if (!isTopModal(viewerId)) return
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    close()
  } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
    e.preventDefault()
    e.stopPropagation()
    step(e.key === 'ArrowLeft' ? -1 : 1)
  }
}

// Focus moves onto the viewer once the render that shows it has run (as ui/Modal).
function focusIn() {
  void nextTick(() => {
    openFocusTarget({ open: shown.value !== null, panel: viewer.value, isTop: isTopModal(viewerId), active: document.activeElement })?.focus()
  })
}

// Capture phase, only while open and on top: the window's own shortcuts must not see
// these keys. The stack z-index is set before the render that shows the viewer.
watch(shown, (now, before) => {
  if (now !== null && before === null) {
    zIndex.value = pushModal(viewerId)
    window.addEventListener('keydown', onKey, true)
    dialogFocus.opened()
    focusIn()
  } else if (now === null && before !== null) {
    removeModal(viewerId)
    window.removeEventListener('keydown', onKey, true)
    dialogFocus.closed()
  }
})
// The entry may go away (paging, switching session) with the viewer open.
watch(() => props.images.length, (n) => {
  if (shown.value !== null && shown.value >= n) close()
})
onBeforeUnmount(() => {
  removeModal(viewerId)
  window.removeEventListener('keydown', onKey, true)
  // A no-op unless the viewer is still open (paging, switching session).
  dialogFocus.closed()
})
</script>

<template>
  <div class="flex flex-wrap gap-1.5">
    <button
      v-for="(img, ii) in images"
      :key="ii"
      type="button"
      class="cursor-zoom-in rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      :title="t('streamLog.promptImages.open')"
      :aria-label="t('streamLog.promptImages.open')"
      @click="open(ii)"
    >
      <img
        :src="imageDataUrl(img)"
        class="max-h-40 max-w-48 rounded-md border border-primary/20 object-contain"
        :alt="t('streamLog.promptImages.alt')"
      />
    </button>

    <!-- Teleported: a transformed ancestor in the log would trap position: fixed. -->
    <Teleport to="body">
      <div
        v-if="shown !== null && images[shown]"
        ref="viewer"
        class="fixed inset-0 flex flex-col bg-black/85 outline-none"
        :style="{ zIndex }"
        role="dialog"
        aria-modal="true"
        tabindex="-1"
        :aria-label="t('streamLog.promptImages.alt')"
      >
        <div class="flex shrink-0 items-center gap-2 px-4 py-2 text-white/90">
          <span class="min-w-0 flex-1 truncate text-sm">
            {{ t('streamLog.promptImages.alt') }}
            <span v-if="images.length > 1" class="ml-2 text-xs text-white/60">
              {{ t('streamLog.promptImages.count', { index: shown + 1, total: images.length }) }}
            </span>
          </span>
          <button
            type="button"
            class="flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-white/80 hover:bg-white/10 hover:text-white"
            :title="t('streamLog.promptImages.close')"
            :aria-label="t('streamLog.promptImages.close')"
            @click="close"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <div class="relative isolate flex min-h-0 flex-1 items-center justify-center px-14 pb-6">
          <!-- The dark area around the image closes: a mouse shortcut whose keyboard
               equivalents are Esc and the X, so it stays out of the accessibility tree. -->
          <div aria-hidden="true" class="absolute inset-0 -z-10" @click="close" />
          <img
            :src="imageDataUrl(images[shown])"
            :alt="t('streamLog.promptImages.alt')"
            class="max-h-full max-w-full object-contain"
          />
          <template v-if="images.length > 1">
            <button
              type="button"
              class="absolute left-3 top-1/2 flex h-10 w-10 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full bg-white/10 text-white hover:bg-white/20"
              :title="t('streamLog.promptImages.prev')"
              :aria-label="t('streamLog.promptImages.prev')"
              @click="step(-1)"
            >
              <ChevronLeft class="h-5 w-5" />
            </button>
            <button
              type="button"
              class="absolute right-3 top-1/2 flex h-10 w-10 -translate-y-1/2 cursor-pointer items-center justify-center rounded-full bg-white/10 text-white hover:bg-white/20"
              :title="t('streamLog.promptImages.next')"
              :aria-label="t('streamLog.promptImages.next')"
              @click="step(1)"
            >
              <ChevronRight class="h-5 w-5" />
            </button>
          </template>
        </div>
      </div>
    </Teleport>
  </div>
</template>
