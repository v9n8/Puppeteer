<script setup lang="ts">
// Read one chat message — or a whole turn, tool calls included — full screen,
// from the row under each turn (components/sessions/MsgActions.vue). StreamLog
// fills the body. Teleported to body: a log entry can be a `content-visibility`
// container, which would trap a `fixed` overlay inside it.
//
// The body is a selection surface of its own: the bar only covers declared
// areas, and the modal sits outside the log's. Quote and notes go wherever the
// log's surface sends them.
//
// The body is also a ⌘F area of its own (the dialog is the top overlay, so the
// shortcut lands here), and a whole turn has its own show / hide steps button
// (useFullscreenTools): the slot's `log` props carry both to the nested log.
// Both read desktop stores, so StreamLog takes this view from streamLogDesktop
// and the phone controller's bundle never pulls it in.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronsDownUp, ChevronsUpDown, Search } from 'lucide-vue-next'
import FindBar from '@/components/FindBar.vue'
import { Button, Modal } from '@/components/ui'
import { usePageFind } from '@/composables/usePageFind'
import { useSelectionSurface, type SelectionSurface } from '@/composables/useSelectionSurface'
import { modKey } from '@/lib/platformLabels'
import { useUILayoutStore } from '@/stores/uiLayout'
import { useFullscreenTools, type FullscreenLogProps } from './useFullscreenTools'

const props = defineProps<{
  open: boolean
  title: string
  /** Markdown the body is rendered from (Copy MD). */
  sources: readonly string[]
  /** The log's own surface; null = Translate and Copy MD only. */
  owner: SelectionSurface | null
  /** A whole turn (nested log): adds the steps button. */
  turn?: boolean
}>()

const emit = defineEmits<{ close: [] }>()

defineSlots<{
  default?: (props: { log: FullscreenLogProps }) => unknown
}>()

const { t } = useI18n()
const mod = modKey()
const uiLayout = useUILayoutStore()
const bodyEl = ref<HTMLElement | null>(null)
const find = usePageFind(bodyEl)

const tools = useFullscreenTools({
  open: () => props.open,
  turn: () => !!props.turn,
  initialStepsOpen: () => uiLayout.stepsCommand.open,
  find,
})

// One Esc handler for the whole Modal panel, wherever focus is in it: the panel
// itself takes focus on open and on a click outside any control (WebKit does not
// focus a clicked button). Capture on the panel: overlays above the dialog
// (QuoteNotePopover, TranslatePopover) take their Esc on window / document
// capture first, and the bar's input never closes find itself and lets the same
// Esc close the dialog.
watch(bodyEl, (el, _old, onCleanup) => {
  const panel = el?.closest<HTMLElement>('[role="dialog"]')
  if (!panel) return
  panel.addEventListener('keydown', tools.onEscape, true)
  onCleanup(() => panel.removeEventListener('keydown', tools.onEscape, true))
})

// The bar unmounts with focus in it however it closes (Esc, its X, the feature
// turned off): focus stays in the dialog, so the next Esc still reaches it.
watch(
  find.open,
  (open) => {
    if (!open && props.open && document.activeElement === document.body) bodyEl.value?.focus({ preventScroll: true })
  },
  { flush: 'post' },
)

// Read through on every use: the log finds its surface only after it mounts,
// i.e. after this child has been set up.
useSelectionSurface({
  el: bodyEl,
  get allow() {
    return props.owner?.allow ?? { translate: true, copyMd: true }
  },
  markdownSource: () => props.sources,
  // A quote closes the view (RT-19): the composer it lands in, focused, is behind it.
  quoteTarget: () => {
    const target = props.owner?.quoteTarget?.()
    if (!target) return null
    return {
      label: target.label,
      append: (text, anchor, note) => {
        target.append(text, anchor, note)
        emit('close')
      },
    }
  },
  capture: () => props.owner?.capture?.() ?? { context: {} },
})
</script>

<template>
  <Teleport to="body">
    <Modal :open="open" :title="title" size="full" scroll-body @close="emit('close')">
      <template #actions>
        <div class="flex items-center gap-1">
          <Button
            v-if="find.enabled.value"
            variant="ghost"
            size="icon-sm"
            :title="t('find.open', { mod })"
            :aria-label="t('find.open', { mod })"
            :aria-pressed="find.open.value"
            :class="{ 'bg-primary/15 text-primary hover:text-primary': find.open.value }"
            @click="find.open.value ? find.closeFind() : find.openFind()"
          >
            <Search class="h-3.5 w-3.5" />
          </Button>
          <Button
            v-if="turn"
            variant="ghost"
            size="icon-sm"
            :title="t(tools.steps.value.open ? 'streamLog.activity.collapse' : 'streamLog.activity.expand')"
            :aria-label="t(tools.steps.value.open ? 'streamLog.activity.collapse' : 'streamLog.activity.expand')"
            @click="tools.toggleSteps()"
          >
            <component :is="tools.steps.value.open ? ChevronsDownUp : ChevronsUpDown" class="h-3.5 w-3.5" aria-hidden="true" />
          </Button>
        </div>
      </template>
      <!-- Outside the body, so its `n/N` is not searched; sticky at the top of the
           scrolling dialog body. -->
      <div v-if="find.open.value" class="sticky top-0 z-20 h-0">
        <FindBar :find="find" class="absolute right-4 top-2" />
      </div>
      <!-- Focusable, not in the Tab order: focus returns here when the bar closes. -->
      <div ref="bodyEl" tabindex="-1" class="px-5 py-4 outline-none">
        <slot :log="tools.nestedLog.value" />
      </div>
    </Modal>
  </Teleport>
</template>
