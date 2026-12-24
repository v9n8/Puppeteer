<script setup lang="ts">
// Lightweight, on-brand dropdown. Provide the trigger via #trigger slot and
// menu items (DropdownItem) in the default slot. Closes on outside click,
// Escape, Tab from a row, or after an item is clicked; all but the outside
// click hand focus back to the trigger. Emits `update:open` so callers can keep
// the trigger visible while open.
//
// The panel is teleported to <body> and positioned `fixed` against the trigger,
// so a scroll container (`overflow-auto`) or a clipping rail around the trigger
// can't cut it off. It opens below the trigger (above with `prefer="above"`),
// flips to the other side when its MEASURED height doesn't fit there, and is
// clamped to the viewport either way — a tall menu (e.g. a PR session's
// actions) stays fully visible. It is re-placed when its size changes while
// open, staying on the side it opened on.
import { ref, nextTick, onBeforeUnmount, watch } from 'vue'
import { isImeKey } from '@/lib/imeKey'
import { registerMenu, returnFocusFrom } from '@/lib/dialogFocus'

const props = withDefaults(
  defineProps<{
    align?: 'left' | 'right'
    /** Side tried first, e.g. `above` for a trigger at the bottom of its content. */
    prefer?: 'below' | 'above'
  }>(),
  { align: 'right', prefer: 'below' },
)
const emit = defineEmits<{ (e: 'update:open', open: boolean): void }>()

const GAP = 6
const EDGE_MARGIN = 8

const open = ref(false)
const root = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
const pos = ref({ x: 0, y: 0 })
/** Side chosen for this opening; null until first measured. */
let side: 'below' | 'above' | null = null

async function place() {
  const anchor = root.value?.getBoundingClientRect()
  if (!anchor) return
  // First paint below the trigger (hidden by the transition's opacity), then
  // correct from the panel's real size.
  pos.value = { x: anchor.left, y: anchor.bottom + GAP }
  await nextTick()
  const el = panel.value
  if (!el) return
  const { width, height } = el.getBoundingClientRect()
  const vw = window.innerWidth
  const vh = window.innerHeight
  let x = props.align === 'right' ? anchor.right - width : anchor.left
  x = Math.max(EDGE_MARGIN, Math.min(x, vw - width - EDGE_MARGIN))
  const below = anchor.bottom + GAP
  const above = anchor.top - GAP - height
  const fitsBelow = below + height <= vh - EDGE_MARGIN
  const fitsAbove = above >= EDGE_MARGIN
  // Keep the side picked when the menu opened while it still fits, so a panel
  // that resizes (async rows, a search narrowing the list) doesn't jump across
  // the trigger. Otherwise: the preferred side if it fits, else the other if it
  // fits, else whichever side has more room.
  if (side === null || (side === 'below' ? !fitsBelow : !fitsAbove)) {
    side =
      props.prefer === 'above'
        ? fitsAbove ? 'above' : fitsBelow || vh - anchor.bottom > anchor.top ? 'below' : 'above'
        : fitsBelow ? 'below' : fitsAbove || anchor.top > vh - anchor.bottom ? 'above' : 'below'
  }
  // `above` is recomputed from the current height, so the panel grows upward
  // away from the trigger instead of down over it.
  let y = side === 'below' ? below : above
  y = Math.max(EDGE_MARGIN, Math.min(y, vh - height - EDGE_MARGIN))
  pos.value = { x, y }
}

// A dialog an item opens can render before this menu's click handler closes it
// (on a real click the row's listener and the panel's run with a render between
// them): while open, the menu tells that dialog its opener is the trigger, not
// the row that is about to unmount.
let unregisterMenu: (() => void) | null = null
function setOpen(v: boolean) {
  if (open.value === v) return
  open.value = v
  bind(v)
  unregisterMenu?.()
  unregisterMenu = v ? registerMenu({ panel: () => panel.value, returnTo: triggerButton }) : null
  emit('update:open', v)
  if (v) {
    side = null
    place()
  }
}
function toggle(e: MouseEvent) {
  // A disabled Button has pointer-events-none, so its click lands on this
  // wrapper — don't open the menu for a disabled trigger.
  if ((e.currentTarget as HTMLElement).querySelector(':scope > :disabled')) return
  setOpen(!open.value)
}
function close() { setOpen(false) }
function triggerButton(): HTMLElement | null {
  return root.value?.querySelector<HTMLElement>('button, [href], [tabindex]:not([tabindex="-1"])') ?? null
}
// An item was activated, or Esc / Tab pressed with focus in the menu: focus goes
// back to the trigger (WAI-ARIA menu button) before the panel unmounts. An
// outside click does not come here: focus stays where the user clicked.
function closeToTrigger() {
  returnFocusFrom(panel.value, triggerButton())
  close()
}
// Tab from a row leaves the menu: close it with focus on the trigger and let the
// key go on, so focus moves on from the trigger. The panel lives in <body>, so Tab
// inside it would otherwise walk out of a dialog the menu was opened in. A form in
// the panel (a search field, checklist rows) keeps its native Tab: that is how the
// user walks its fields.
function onPanelKeydown(e: KeyboardEvent) {
  if (e.key !== 'Tab' || isImeKey(e)) return
  const from = e.target
  if (from === panel.value || (from instanceof Element && from.matches('[role^="menuitem"]'))) closeToTrigger()
}

function inside(t: EventTarget | null) {
  return t instanceof Node && (!!root.value?.contains(t) || !!panel.value?.contains(t))
}
function onDoc(e: Event) {
  if (!inside(e.target)) close()
}
// ↑ ↓ walk the rows of the menu (of the open submenu while focus is in one),
// wrapping at the ends. A text field keeps its own arrow keys.
function moveFocus(step: 1 | -1) {
  const active = document.activeElement
  const sub = active instanceof Element && panel.value?.contains(active)
    ? active.closest<HTMLElement>('[data-submenu-panel]')
    : null
  const scope = sub ?? panel.value
  if (!scope) return
  const rows = [...scope.querySelectorAll<HTMLElement>('button:not(:disabled)')]
    .filter((el) => el.closest('[data-submenu-panel]') === sub)
  if (!rows.length) return
  const at = active instanceof HTMLElement ? rows.indexOf(active) : -1
  const next = at === -1 ? (step === 1 ? 0 : rows.length - 1) : (at + step + rows.length) % rows.length
  rows[next].focus()
}
function onKey(e: Event) {
  const pressed = (e as KeyboardEvent).key
  // Esc is taken here: a panel or Modal behind the menu must not close with it.
  // The Esc that cancels IME text in a field of the menu is not a close.
  if (pressed === 'Escape') {
    if (isImeKey(e as KeyboardEvent)) return
    e.preventDefault()
    e.stopPropagation()
    closeToTrigger()
  } else if ((pressed === 'ArrowDown' || pressed === 'ArrowUp') && !(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) {
    e.preventDefault()
    moveFocus(pressed === 'ArrowDown' ? 1 : -1)
  }
}
// Follow the trigger when something around it scrolls (a live run's stream
// auto-scrolls) or the window resizes, rather than closing under the user.
let rafId = 0
function reposition(e?: Event) {
  if (e && inside(e.target)) return // scrolling the menu's own list
  if (rafId) return
  rafId = requestAnimationFrame(() => {
    rafId = 0
    if (open.value) place()
  })
}

// The panel can change size while open (rows loaded after opening, a search
// or filter narrowing the list): re-place it, or it stays where its first,
// smaller size put it and runs over the trigger / off-screen.
let resizeObserver: ResizeObserver | null = null
watch(panel, (el) => {
  resizeObserver?.disconnect()
  resizeObserver = null
  if (!el || typeof ResizeObserver === 'undefined') return
  resizeObserver = new ResizeObserver(() => reposition())
  resizeObserver.observe(el)
})

function bind(on: boolean) {
  const m = on ? 'addEventListener' : 'removeEventListener'
  document[m]('mousedown', onDoc)
  document[m]('keydown', onKey)
  document[m]('scroll', reposition, true)
  window[m]('resize', reposition)
}
onBeforeUnmount(() => {
  bind(false)
  unregisterMenu?.()
  resizeObserver?.disconnect()
  cancelAnimationFrame(rafId)
})
</script>

<template>
  <div ref="root" class="relative inline-flex">
    <!-- Only catches the click bubbling from the trigger button (Enter / Space on it click too). -->
    <span role="presentation" class="inline-flex" @click="toggle">
      <slot name="trigger" :open="open" />
    </span>
    <Teleport to="body">
      <transition
        enter-active-class="transition-opacity duration-150 ease-out"
        enter-from-class="opacity-0"
        leave-active-class="transition-opacity duration-100 ease-in"
        leave-to-class="opacity-0"
      >
        <div
          v-if="open"
          ref="panel"
          role="menu"
          tabindex="-1"
          class="ui-popover fixed z-[100] min-w-44 rounded-card border border-popover-border bg-popover p-1 outline-none"
          :style="{ left: `${pos.x}px`, top: `${pos.y}px` }"
          @click="closeToTrigger"
          @keydown="onPanelKeydown"
        >
          <slot />
        </div>
      </transition>
    </Teleport>
  </div>
</template>
