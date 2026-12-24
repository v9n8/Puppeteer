<script setup lang="ts">
// Shared dialog: dimmed overlay + centered panel, Esc / overlay-click to close,
// optional title + close button + footer. Replaces the hand-rolled
// `fixed inset-0 z-50 …` overlays repeated across the app. Focus moves into the
// dialog when it opens, and Tab / Shift+Tab stay inside it.
import { computed, nextTick, ref, watch, onBeforeUnmount, useId, useSlots } from 'vue'
import { useI18n } from 'vue-i18n'
import { X } from 'lucide-vue-next'
import { cn } from '@/lib/utils'
import { addKeydownNextTick } from '@/lib/deferredListener'
import { isTopModal, pushModal, removeModal } from '@/lib/modalStack'
import { trackDialogFocus } from '@/lib/dialogFocus'
import { openFocusTarget, tabbablesIn, tabTargets } from '@/lib/dialogTrap'
import { isImeKey } from '@/lib/imeKey'

const props = withDefaults(defineProps<{
  open: boolean
  title?: string
  size?: 'sm' | 'md' | 'wide' | 'lg' | 'xl' | '2xl' | 'full'
  /** When false, hides the X and disables Esc / overlay-click dismissal. */
  closable?: boolean
  /** When false, clicking the dimmed overlay won't close it (X / Esc still do).
   *  Mirrors Drawer: a stray click must not discard a half-typed edit. */
  dismissOnOverlay?: boolean
  /** Caps panel height and makes the body scroll. */
  scrollBody?: boolean
  /** Suppress the built-in header (the body provides its own). Esc / overlay
   *  dismissal still work when `closable`. */
  hideHeader?: boolean
  /** Accessible name when there is no built-in title (e.g. `hideHeader`). */
  ariaLabel?: string
}>(), {
  size: 'md',
  closable: true,
  dismissOnOverlay: true,
  scrollBody: false,
  hideHeader: false,
})

const emit = defineEmits<{ close: []; 'update:open': [value: boolean] }>()
const slots = useSlots()
const { t } = useI18n()
const titleId = useId()

const SIZES = { sm: 'max-w-md', md: 'max-w-lg', wide: 'max-w-[640px]', lg: 'max-w-2xl', xl: 'max-w-3xl', '2xl': 'max-w-[1100px]', full: 'max-w-[96vw]' }
// `2xl` and `full` keep a fixed height with `scrollBody`, so a body that switches
// tabs doesn't make the panel jump; the others fit their content up to 80vh.
const panelClass = computed(() =>
  cn(
    'ui-modal w-full rounded-lg border border-popover-border bg-popover shadow-2xl shadow-black/30 outline-none',
    SIZES[props.size],
    props.scrollBody &&
      (props.size === 'full'
        ? 'h-[94vh] flex flex-col overflow-hidden'
        : props.size === '2xl'
          ? 'h-[86vh] flex flex-col overflow-hidden'
          : 'max-h-[80vh] flex flex-col overflow-hidden'),
  ),
)

function close() {
  if (!props.closable) return
  emit('close')
  emit('update:open', false)
}

function onOverlayClick() {
  if (!props.dismissOnOverlay) return
  close()
}

const modalId = Symbol('modal')
const zIndex = ref(50)
const panel = ref<HTMLElement | null>(null)
// Focus goes back to whatever had it when the dialog opened (lib/dialogFocus).
const dialogFocus = trackDialogFocus(modalId, () => panel.value)

// Only the newest open dialog takes Escape and Tab (lib/modalStack). The Esc that
// cancels IME text in one of its fields bubbles here too: it is not a close.
function onKey(e: KeyboardEvent) {
  if (isImeKey(e)) return
  if (e.key === 'Escape' && isTopModal(modalId)) close()
  else if (e.key === 'Tab') trapTab(e)
}

// Tab and Shift+Tab cycle through the top dialog's controls and never reach the page
// behind (lib/dialogTrap). This window listener runs after the dialog's own handlers:
// one that took the key (a field that indents) keeps it.
function trapTab(e: KeyboardEvent) {
  const targets = tabTargets(e, {
    isTop: isTopModal(modalId),
    panel: panel.value,
    active: document.activeElement,
    body: document.body,
    tabbables: () => (panel.value ? tabbablesIn(panel.value, (el) => getComputedStyle(el).visibility) : []),
  })
  if (!targets) return
  e.preventDefault()
  // A control can still refuse focus: the next one in line gets it, the panel last.
  for (const el of targets) {
    el.focus()
    if (document.activeElement === el) return
  }
}

// Focus moves into the dialog once the render that shows it has run. The dialog's own
// open-time focus (a field, a button) is queued earlier in the same flush and wins.
function focusIn() {
  void nextTick(() => {
    openFocusTarget({ open: props.open, panel: panel.value, isTop: isTopModal(modalId), active: document.activeElement })?.focus()
  })
}

// Listener goes on one tick late: when this dialog is opened by an Esc press
// (e.g. "discard changes?"), that same event must not close it again.
let removeKey: (() => void) | null = null
function unbindKey() {
  removeKey?.()
  removeKey = null
}

watch(
  () => props.open,
  (open) => {
    unbindKey()
    if (open) {
      zIndex.value = pushModal(modalId)
      removeKey = addKeydownNextTick(window, onKey)
      dialogFocus.opened()
      focusIn()
    } else {
      removeModal(modalId)
      dialogFocus.closed()
    }
  },
  { immediate: true },
)
onBeforeUnmount(() => {
  removeModal(modalId)
  unbindKey()
  // A no-op unless the dialog is unmounted while still open (a parent `v-if`).
  dialogFocus.closed()
})
</script>

<template>
  <Teleport to="body">
  <div
    v-if="open"
    class="ui-backdrop fixed inset-0 flex items-center justify-center bg-black/50 p-4"
    :style="{ zIndex }"
  >
    <!-- The click target around the panel: a mouse shortcut whose keyboard
         equivalents are Esc and the X, so it stays out of the accessibility tree.
         Below the panel in the backdrop's stacking context. -->
    <div aria-hidden="true" class="absolute inset-0 -z-10" @click="onOverlayClick" />
    <div
      ref="panel"
      :class="panelClass"
      role="dialog"
      aria-modal="true"
      tabindex="-1"
      :aria-label="ariaLabel"
      :aria-labelledby="!hideHeader && (title || slots.header) ? titleId : undefined"
    >
      <!-- Header -->
      <div
        v-if="!hideHeader && (title || slots.header || closable)"
        class="flex items-center gap-2 border-b border-border px-4 py-3 shrink-0"
      >
        <!-- A custom header still names the dialog: the label is the whole slot. -->
        <div v-if="slots.header" :id="titleId" class="flex flex-1 items-center gap-2">
          <slot name="header" />
        </div>
        <h3 v-else :id="titleId" class="text-sm font-semibold flex-1">{{ title }}</h3>
        <button
          v-if="closable"
          class="flex items-center justify-center h-7 w-7 rounded-md text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer shrink-0"
          :aria-label="t('common.close')"
          :title="t('common.closeEsc')"
          @click="close"
        >
          <X class="h-4 w-4" />
        </button>
      </div>

      <!-- Body -->
      <div :class="scrollBody ? 'flex-1 overflow-auto min-h-0' : ''">
        <slot />
      </div>

      <!-- Footer -->
      <div v-if="slots.footer" class="flex items-center justify-end gap-2 border-t border-border px-4 py-3 shrink-0">
        <slot name="footer" />
      </div>
    </div>
  </div>
  </Teleport>
</template>
