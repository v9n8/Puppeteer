<script setup lang="ts">
// ⓘ beside a label, holding the explanation that used to sit under the field
// as a paragraph (UX-33). The browser's `title` shows late, can't wrap to a
// readable width and never opens from the keyboard, so this one:
//  - opens at once on hover or keyboard focus, and closes when they leave;
//  - stays open (pinned) after a click, until Esc, a click outside or another click;
//  - is teleported to <body> and placed by lib/tooltipPosition, so it is never
//    clipped by a scroll container and never runs off the window.
// The `trigger` slot puts the tip on another control (e.g. the Steer button,
// RT-12): it opens on hover / focus inside it, and a click stays the control's.
// The slot gets `describedby` for the control's `aria-describedby`: the wrapper
// is never focused, so a description on it is never read.
// The optional `content` slot replaces `text` when the tip needs more than one
// plain style (e.g. a small caption line above a path).
import { nextTick, onBeforeUnmount, ref, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { Info } from 'lucide-vue-next'
import { placeTooltip } from '@/lib/tooltipPosition'

defineProps<{ text: string }>()

const { t } = useI18n()
const id = useId()
// The tooltip exists only while shown, so the control's description needs a node that is always there.
const descId = useId()

const trigger = ref<HTMLElement | null>(null)
const tip = ref<HTMLElement | null>(null)
const open = ref(false)
const pinned = ref(false)
/** Null until measured: the tip renders hidden for one frame to read its size. */
const pos = ref<{ left: number; top: number } | null>(null)

function place() {
  const a = trigger.value?.getBoundingClientRect()
  const el = tip.value
  if (!a || !el) return
  const { width, height } = el.getBoundingClientRect()
  const p = placeTooltip(a, { width, height }, { width: window.innerWidth, height: window.innerHeight })
  pos.value = { left: p.left, top: p.top }
}

async function show() {
  if (open.value) return
  open.value = true
  pos.value = null
  bind(true)
  await nextTick()
  place()
}

function hide() {
  if (!open.value) return
  open.value = false
  pinned.value = false
  bind(false)
}

function onLeave() {
  if (!pinned.value) hide()
}

function onClick() {
  if (pinned.value) {
    hide()
    return
  }
  pinned.value = true
  show()
}

function onKeydown(e: KeyboardEvent) {
  if (e.key !== 'Escape') return
  // A pinned tip is open like a popover: its Esc must not also close the Modal under it.
  if (pinned.value) e.stopPropagation()
  hide()
}

// Capture phase, so a click on another control closes the tip before that
// control reacts. The trigger itself is ignored: its own click toggles the pin.
function onPointerDown(e: PointerEvent) {
  if (trigger.value && e.target instanceof Node && trigger.value.contains(e.target)) return
  hide()
}

function bind(on: boolean) {
  const fn = on ? window.addEventListener : window.removeEventListener
  fn('keydown', onKeydown as EventListener, true)
  fn('pointerdown', onPointerDown as EventListener, true)
  fn('resize', place)
  fn('scroll', place, true)
}

onBeforeUnmount(() => bind(false))
</script>

<template>
  <span
    v-if="$slots.trigger"
    ref="trigger"
    class="inline-flex shrink-0"
    @mouseenter="show"
    @mouseleave="onLeave"
    @focusin="show"
    @focusout="onLeave"
  >
    <slot name="trigger" :describedby="text ? descId : undefined" />
    <!-- aria-hidden keeps the copy out of browse mode and out of a parent option's name; aria-describedby still reads it. -->
    <span v-if="text" :id="descId" class="sr-only" aria-hidden="true">{{ text }}</span>
  </span>
  <button
    v-else
    ref="trigger"
    type="button"
    class="relative inline-flex h-4 w-4 shrink-0 before:absolute before:-inset-1.5 before:content-[''] cursor-help items-center justify-center rounded-full transition-colors hover:text-foreground focus-visible:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
    :class="pinned ? 'text-foreground' : 'text-muted-foreground'"
    :aria-label="t('common.moreInfo')"
    :aria-describedby="text ? descId : undefined"
    @mouseenter="show"
    @mouseleave="onLeave"
    @focus="show"
    @blur="onLeave"
    @click="onClick"
  >
    <Info class="h-3.5 w-3.5" />
    <!-- Inside the relative button: no box in the caller's row, and aria-label stays the only name. -->
    <span v-if="text" :id="descId" class="sr-only" aria-hidden="true">{{ text }}</span>
  </button>
  <Teleport to="body">
    <div
      v-if="open"
      :id="id"
      ref="tip"
      role="tooltip"
      class="ui-popover pointer-events-none fixed z-[100] w-max max-w-[min(20rem,calc(100vw-1rem))] whitespace-pre-line rounded-md border border-popover-border bg-popover px-2.5 py-1.5 text-xs leading-relaxed text-popover-foreground shadow-lg shadow-black/20"
      :style="pos ? { left: `${pos.left}px`, top: `${pos.top}px` } : { left: '0px', top: '0px', visibility: 'hidden' }"
    >
      <slot name="content">{{ text }}</slot>
    </div>
  </Teleport>
</template>
