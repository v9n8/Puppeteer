<script setup lang="ts">
// The prompt minimap above the log's floating scroll buttons: one mark per
// prompt of the session, by order (lib/turnMinimap). Hover names the prompt,
// a click jumps to it. Faint until the pointer is in the log, so it never
// competes with the text; hidden on touch-only devices and in small logs.
import { computed, nextTick, ref, toRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useElementSize, useEventListener, useMediaQuery } from '@vueuse/core'
import {
  markIndexOf, minimapMarks, minimapVisible, rovingIndex, seqAtY, stripClickSeq, stripHeight, wheelScrollPx,
  type MinimapMark,
} from '@/lib/turnMinimap'
import { promptTime } from '@/lib/turnTimes'

const props = defineProps<{
  /** Every prompt of the session, in order (`navTurns`). */
  turns: readonly { label: string; at?: number }[]
  /** Prompt being read (0-based), -1 for none. */
  active: number
  /** Prompt still running, -1 for none. */
  live: number
  /** The log's scroller: its size decides whether and how tall the strip shows. */
  scrollEl: HTMLElement | null
}>()
const emit = defineEmits<{ jump: [seq: number] }>()
const { t } = useI18n()

const scrollEl = toRef(props, 'scrollEl')
// Border box: the size of the log as the reader sees it, gutters included.
const { width, height } = useElementSize(scrollEl, { width: 0, height: 0 }, { box: 'border-box' })
const finePointer = useMediaQuery('(any-pointer: fine)')
const inLog = ref(false)
useEventListener(scrollEl, 'pointerenter', () => (inLog.value = true))
useEventListener(scrollEl, 'pointerleave', () => (inLog.value = false))

const visible = computed(() => minimapVisible(props.turns.length, width.value, height.value, finePointer.value))
const stripPx = computed(() => stripHeight(height.value))
const marks = computed(() => minimapMarks(props.turns.length, stripPx.value))
const activeMark = computed(() => markIndexOf(marks.value, props.active))
const liveMark = computed(() => markIndexOf(marks.value, props.live))

const navEl = ref<HTMLElement | null>(null)
const hoverSeq = ref(-1)
const focusIdx = ref(0)
const focused = ref(false)
// One Tab stop (roving tabindex): the mark being read, until the reader moves focus.
watch(activeMark, (i) => {
  if (!focused.value) focusIdx.value = Math.max(0, i)
}, { immediate: true })
const tabIdx = computed(() => Math.min(focusIdx.value, marks.value.length - 1))

function stripY(e: MouseEvent): number {
  return e.clientY - (navEl.value?.getBoundingClientRect().top ?? 0)
}

function onPointerMove(e: PointerEvent) {
  hoverSeq.value = seqAtY(stripY(e), props.turns.length, stripPx.value)
}

// Index of the mark button an event came from (clicks and keys bubble to the strip); -1 for none.
function markIndexAt(e: Event): number {
  const btn = e.target instanceof Element ? e.target.closest<HTMLElement>('[data-mark]') : null
  return btn ? Number(btn.dataset.mark) : -1
}

// The whole strip is the click target, not just the 5 px marks, so a click
// opens the prompt the tooltip names. Enter / Space on a mark (a click with no
// pointer detail) lands here too.
function onClick(e: MouseEvent) {
  const mark = marks.value[markIndexAt(e)]
  const seq = stripClickSeq(e.detail === 0 ? null : stripY(e), mark, props.turns.length, stripPx.value)
  if (seq < 0) return
  focusIdx.value = Math.max(0, markIndexOf(marks.value, seq))
  emit('jump', seq)
}

// The strip sits beside the scroller, not in it: pass the wheel on so the log
// still scrolls under the pointer. Passive, so pinch / zoom keep working.
function onWheel(e: WheelEvent) {
  const el = props.scrollEl
  const top = el ? wheelScrollPx(e, el.clientHeight) : 0
  if (el && top) el.scrollBy({ top })
}

function onKeydown(e: KeyboardEvent) {
  const i = markIndexAt(e)
  const next = i < 0 ? null : rovingIndex(i, e.key, marks.value.length)
  if (next === null) return
  e.preventDefault()
  focusIdx.value = next
  void nextTick(() => navEl.value?.querySelector<HTMLButtonElement>(`[data-mark="${next}"]`)?.focus())
}
// Bound here, not in the template: the strip is a pointer shortcut over the mark
// buttons, which stay the keyboard path.
useEventListener(navEl, 'click', onClick)
useEventListener(navEl, 'keydown', onKeydown)

// Only keyboard focus shows the tooltip: a click focuses the button on WebView2.
function onMarkFocus(e: FocusEvent, i: number) {
  focusIdx.value = i
  focused.value = (e.target as Element).matches(':focus-visible')
}

function markLabel(m: MinimapMark): string {
  const text = props.turns[m.first]?.label || t('run.promptNoText')
  return m.last > m.first
    ? t('run.minimap.jumpRange', { from: m.first + 1, to: m.last + 1, text })
    : t('run.minimap.jump', { n: m.first + 1, text })
}

function barClass(i: number): string {
  const tone = i === activeMark.value
    ? 'w-4 bg-primary'
    : i === liveMark.value
      ? 'w-2.5 bg-emerald-500 dark:bg-emerald-400'
      : 'w-2 bg-foreground/40 group-hover:w-3 group-hover:bg-foreground/70'
  return i === liveMark.value ? `${tone} animate-pulse` : tone
}

// The tooltip follows the pointer, else the focused mark.
const tipSeq = computed(() => {
  if (hoverSeq.value >= 0) return hoverSeq.value
  return focused.value ? (marks.value[tabIdx.value]?.first ?? -1) : -1
})
const tipTurn = computed(() => props.turns[tipSeq.value])
const tipTime = computed(() => promptTime(tipTurn.value?.at))
const tipTop = computed(() => ((tipSeq.value + 0.5) * stripPx.value) / Math.max(1, props.turns.length))
</script>

<template>
  <nav
    v-if="visible"
    ref="navEl"
    role="navigation"
    :aria-label="t('run.minimap.label')"
    class="pointer-events-auto relative mb-1 w-8 cursor-pointer transition-opacity hover:opacity-100 focus-within:opacity-100"
    :class="inLog ? 'opacity-60' : 'opacity-25'"
    :style="{ height: `${stripPx}px` }"
    @pointermove="onPointerMove"
    @pointerleave="hoverSeq = -1"
    @wheel.passive="onWheel"
  >
    <button
      v-for="(m, i) in marks"
      :key="i"
      type="button"
      :data-mark="i"
      class="group absolute right-0 flex h-[5px] w-8 cursor-pointer items-center justify-end rounded-sm pr-1 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-primary"
      :style="{ top: `${m.top - 2.5}px` }"
      :tabindex="i === tabIdx ? 0 : -1"
      :aria-label="markLabel(m)"
      :aria-current="i === activeMark ? 'step' : undefined"
      @focus="onMarkFocus($event, i)"
      @blur="focused = false"
    >
      <span class="block h-0.5 rounded-full transition-[width,background-color]" :class="barClass(i)" />
    </button>
    <div
      v-if="tipTurn"
      role="tooltip"
      class="pointer-events-none absolute right-full mr-2 w-64 -translate-y-1/2 rounded-md border border-border bg-popover px-2.5 py-1.5 shadow-md"
      :style="{ top: `${tipTop}px` }"
    >
      <div class="flex items-center gap-1.5 text-2xs font-mono tabular-nums text-foreground/50">
        <span>#{{ tipSeq + 1 }}</span>
        <span v-if="tipTime">{{ tipTime.text }}</span>
        <span v-if="tipSeq === live" class="font-sans text-emerald-600 dark:text-emerald-400">{{ t('run.minimap.live') }}</span>
      </div>
      <p
        class="mt-0.5 line-clamp-2 whitespace-normal break-words text-xs leading-snug"
        :class="tipTurn.label ? 'text-foreground' : 'italic text-foreground/40'"
      >{{ tipTurn.label || t('run.promptNoText') }}</p>
    </div>
  </nav>
</template>
