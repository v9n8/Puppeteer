<script setup lang="ts">
// Drag handle on the right edge of a list pane (UR-32), or on the left edge of
// a pane on the right (`edge="left"`: dragging left widens it). Put it inside a
// `relative` pane. Drag with the pointer, ← → to step, Home / End for the
// limits, double-click to reset. While dragging only `drag` fires; `commit`
// fires once on release or key, which is when the width is stored.
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { LIST_PANE_MAX, LIST_PANE_MIN, paneDragWidth, paneKeyWidth } from '@/lib/listPaneWidth'

const props = withDefaults(defineProps<{
  width: number
  min?: number
  max?: number
  edge?: 'left' | 'right'
  /** Accessible name; the list screens' "Resize the list" when not given. */
  label?: string
}>(), { min: LIST_PANE_MIN, max: LIST_PANE_MAX, edge: 'right', label: undefined })
const emit = defineEmits<{
  drag: [px: number]
  commit: [px: number]
  reset: []
}>()

const { t } = useI18n()
const dragging = ref(false)
let startX = 0
let startWidth = 0

function onDown(e: PointerEvent) {
  if (e.button !== 0) return
  e.preventDefault()
  dragging.value = true
  startX = e.clientX
  startWidth = props.width
  ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
}

function onMove(e: PointerEvent) {
  if (dragging.value) emit('drag', paneDragWidth(startWidth, e.clientX - startX, props.edge))
}

function onUp(e: PointerEvent) {
  if (!dragging.value) return
  dragging.value = false
  emit('commit', paneDragWidth(startWidth, e.clientX - startX, props.edge))
}

function onKey(e: KeyboardEvent) {
  const next = paneKeyWidth(e.key, props.width, { min: props.min, max: props.max }, props.edge)
  if (next === null) return
  e.preventDefault()
  emit('commit', next)
}
</script>

<template>
  <!-- eslint-disable-next-line vuejs-accessibility/no-static-element-interactions -- a focusable separator is a widget (ARIA 1.2 window splitter); aria-query lists separator as structure only -->
  <div
    role="separator"
    aria-orientation="vertical"
    tabindex="0"
    :aria-label="label ?? t('common.resizeList')"
    :aria-valuenow="width"
    :aria-valuemin="min"
    :aria-valuemax="max"
    :title="label ?? t('common.resizeList')"
    class="group absolute inset-y-0 z-20 flex w-3 cursor-col-resize touch-none justify-center focus-visible:outline-none"
    :class="edge === 'left' ? '-left-1.5' : '-right-1.5'"
    @pointerdown="onDown"
    @pointermove="onMove"
    @pointerup="onUp"
    @pointercancel="onUp"
    @dblclick="emit('reset')"
    @keydown="onKey"
  >
    <span
      class="h-full transition-colors group-hover:w-0.5 group-hover:bg-primary group-focus-visible:w-0.5 group-focus-visible:bg-primary"
      :class="dragging ? 'w-0.5 bg-primary' : 'w-px'"
    />
  </div>
</template>
