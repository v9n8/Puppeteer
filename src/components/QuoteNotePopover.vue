<script setup lang="ts">
// The note asked for before a quote goes into the composer (UX-46): the
// excerpt, a note field, Close and Save. Opened by the selection toolbar's Quote
// and by the Quote under a turn; SelectionToolbar.vue renders it. Dragged by its
// header, resized from its bottom-right corner, always inside the window
// (useDragPosition). Each opening starts next to where Quote was clicked: where
// it was dragged last time is not remembered (as in AWOG). Laid out as the v3
// popovers are (36px header, 12px body, 28px buttons); the excerpt is in the one
// Quote style at the conversation's 14px (DS-3). A blank note asks first (UX-176).
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Quote } from 'lucide-vue-next'
import { Button, Textarea } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useDragPosition } from '@/composables/useDragPosition'
import { isImeKey } from '@/lib/imeKey'
import { isBlankNote } from '@/lib/quote'
import { toolbarPosition } from '@/lib/selectionSurface'
import QuoteExcerpt from './QuoteExcerpt.vue'

const props = defineProps<{
  text: string
  /** Name of the session the quote goes to. */
  target: string
  /** What Quote was clicked from: the popover opens under it, or above it near the bottom. */
  at: { left: number; top: number; bottom: number }
}>()

const emit = defineEmits<{ save: [note: string]; close: [] }>()

const { t } = useI18n()
const { confirm } = useConfirm()

const WIDTH = 320
const rootEl = ref<HTMLElement | null>(null)
const noteField = ref<InstanceType<typeof Textarea> | null>(null)
const note = ref('')
// Hidden until measured and placed, so it never flashes at the top-left corner.
const placed = ref(false)
// The blank-note confirm is open. The confirm sits below this popover's z-[70]
// (modalStack), so the popover and its click-catcher hide until it is answered;
// staying mounted keeps the excerpt, the note, the place and the size.
const asking = ref(false)
const { pos, size, startMove, startResize } = useDragPosition(rootEl, { minWidth: 240, maxWidth: 560, minHeight: 160 })

const heading = computed(() => t('selection.quote', { target: props.target }))
const style = computed(() => ({
  left: `${pos.value.x}px`,
  top: `${pos.value.y}px`,
  width: `${size.value?.width ?? WIDTH}px`,
  ...(size.value ? { height: `${size.value.height}px` } : {}),
  visibility: placed.value ? undefined : ('hidden' as const),
}))

function focusNote() {
  ;(noteField.value?.$el as HTMLTextAreaElement | undefined)?.focus({ preventScroll: true })
}

// A quote needs a note. On a blank one, Cancel (focused, also Esc and a click
// outside) goes back to typing; only the explicit Discard drops the quote.
async function save() {
  if (asking.value) return
  if (!isBlankNote(note.value)) return emit('save', note.value)
  asking.value = true
  const discard = await confirm({
    title: t('selection.quoteNote.blankTitle'),
    message: t('selection.quoteNote.blankMessage'),
    cancelLabel: t('selection.quoteNote.keepTyping'),
    confirmLabel: t('selection.quoteNote.discard'),
    focusCancel: true,
  })
  asking.value = false
  if (discard) return emit('close')
  await nextTick()
  focusNote()
}

// Enter or ⌘Enter saves, Shift+Enter is a new line. Not while an IME is
// composing: its Enter picks the candidate.
function onNoteKeydown(e: KeyboardEvent) {
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing || e.keyCode === 229) return
  e.preventDefault()
  save()
}

// Capture phase: Esc closes this popover, not the dialog it may sit over (MessageFullscreen).
// While the blank-note confirm is open, Esc is the confirm's.
function onKeydown(e: KeyboardEvent) {
  if (asking.value || e.key !== 'Escape' || isImeKey(e)) return
  e.preventDefault()
  e.stopPropagation()
  emit('close')
}

onMounted(async () => {
  window.addEventListener('keydown', onKeydown, true)
  await nextTick()
  const el = rootEl.value
  if (!el) return
  pos.value = toolbarPosition(
    props.at,
    { width: el.offsetWidth, height: el.offsetHeight },
    { width: window.innerWidth, height: window.innerHeight },
  )
  placed.value = true
  focusNote()
})
onUnmounted(() => window.removeEventListener('keydown', onKeydown, true))
</script>

<template>
  <Teleport to="body">
    <!-- Takes the clicks outside: they do not close the popover, so a half-typed note is never lost. -->
    <div v-show="!asking" class="fixed inset-0 z-[70]" @mousedown.prevent />
    <div
      v-show="!asking"
      ref="rootEl"
      role="dialog"
      aria-modal="true"
      :aria-label="heading"
      class="fixed z-[70] flex flex-col overflow-hidden rounded-xl border border-popover-border bg-popover shadow-xl shadow-black/30"
      :style="style"
    >
      <div
        class="flex h-9 shrink-0 cursor-move select-none items-center gap-1.5 border-b border-border px-3 text-sm font-medium"
        :title="t('selection.quoteNote.move')"
        @pointerdown="startMove"
      >
        <Quote class="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
        <span class="truncate" :title="heading">{{ heading }}</span>
      </div>
      <div class="flex min-h-0 flex-1 flex-col gap-2 p-3">
        <div class="max-h-[8.2em] shrink-0 overflow-y-auto">
          <QuoteExcerpt :text="text" class="text-md leading-[1.6]" />
        </div>
        <Textarea
          ref="noteField"
          v-model="note"
          size="md"
          rows="3"
          class="min-h-0 flex-1 resize-none"
          :placeholder="t('selection.quoteNote.notePlaceholderKeys')"
          :aria-label="t('selection.quoteNote.notePlaceholder')"
          @keydown="onNoteKeydown"
        />
      </div>
      <!-- The keys (↵ save · ⇧↵ new line) live in the placeholder: a row of its own was cut off in a narrow popover. -->
      <div class="flex shrink-0 justify-end gap-2 px-3 pb-3">
        <Button variant="ghost" size="xs" @click="emit('close')">{{ t('common.close') }}</Button>
        <Button size="xs" @click="save">{{ t('common.save') }}</Button>
      </div>
      <!-- Visible grip (UX-65): the note field fills the popover, so this corner sizes it. -->
      <div
        class="absolute bottom-0 right-0 flex h-4 w-4 cursor-nwse-resize items-end justify-end p-0.5 text-muted-foreground/60 hover:text-foreground"
        :title="t('selection.quoteNote.resize')"
        @pointerdown="startResize"
      >
        <svg class="h-2.5 w-2.5" viewBox="0 0 10 10" aria-hidden="true">
          <path d="M9 1 1 9M9 5 5 9" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none" />
        </svg>
      </div>
    </div>
  </Teleport>
</template>
