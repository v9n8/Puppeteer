<script setup lang="ts">
// Menu anchored to a POINT (a right-click) instead of to a trigger element.
//
// Same panel and same items as DropdownMenu — the app should not have two
// different-looking menus depending on whether you clicked a ⋯ button or
// right-clicked a row. Only the way it is summoned differs, so only that lives
// here; everything inside is the shared DropdownItem / DropdownSeparator.
//
// Teleported to <body> so it floats above drawers and modals, and clamped to the
// viewport from its MEASURED size — a long menu opened near the bottom edge
// slides up to fit rather than running off-screen.
//
// An item, Esc or Tab hands focus back to what had it when the menu opened (the
// row a Shift+F10 came from); an outside press leaves focus where the user clicked.
import { nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { isImeKey } from '@/lib/imeKey'
import { openerFor, registerMenu, returnFocusFrom } from '@/lib/dialogFocus'

const props = defineProps<{ open: boolean; x: number; y: number }>()
const emit = defineEmits<{ close: [] }>()

const EDGE_MARGIN = 8

const panel = ref<HTMLElement | null>(null)
const pos = ref({ x: props.x, y: props.y })

// Where focus goes when the menu closes: what had focus as it opened. Recorded on the
// closed → open transition, before place() moves focus into the panel.
let returnTo: HTMLElement | null = null
let closedByOutside = false
let unregisterMenu: (() => void) | null = null

// Before the panel unmounts — unless the item focused something itself, or a dialog it
// opened is already on top (that dialog took `returnTo` as its opener).
function returnFocus() {
  returnFocusFrom(panel.value, returnTo, document, { lostToBody: true })
}
function closeAndReturn() {
  returnFocus()
  emit('close')
}

async function place() {
  pos.value = { x: props.x, y: props.y }
  await nextTick()
  const el = panel.value
  if (!el) return
  const { width, height } = el.getBoundingClientRect()
  pos.value = {
    x: Math.max(EDGE_MARGIN, Math.min(props.x, window.innerWidth - width - EDGE_MARGIN)),
    y: Math.max(EDGE_MARGIN, Math.min(props.y, window.innerHeight - height - EDGE_MARGIN)),
  }
  // So ↑ ↓ Enter work at once (the keyboard-opened menu has no pointer to aim with).
  moveFocus(1)
}

// Dismiss on outside interaction / Escape. Pointerdowns INSIDE the panel are
// ignored: this is a capture-phase handler, so closing here would tear the menu
// down before the item's click fires and the action would never run.
function onGlobalPointer(e: PointerEvent) {
  if (panel.value && e.target instanceof Node && panel.value.contains(e.target)) return
  // Focus goes where the user clicked, not back.
  closedByOutside = true
  emit('close')
}
// ↑ ↓ walk the rows (of the open submenu while focus is in one), wrapping at the
// ends — the same as the ⋯ DropdownMenu.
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
  rows[at === -1 ? (step === 1 ? 0 : rows.length - 1) : (at + step + rows.length) % rows.length].focus()
}
function onKeydown(e: KeyboardEvent) {
  // A key of an input method composition (the Esc that cancels it) is not the menu's.
  if (isImeKey(e)) return
  const pressed = e.key
  if (pressed === 'Escape') {
    // This listener is on window in the capture phase, so it runs before the submenu's own
    // Escape (close just that submenu): leave the key to it while focus is inside one.
    const active = document.activeElement
    if (active instanceof Element && active.closest('[data-submenu-panel]')) return
    // Taken here: a Modal or drawer behind the menu closes on a bubbling window Esc.
    e.preventDefault()
    e.stopPropagation()
    closeAndReturn()
  }
  else if (pressed === 'ArrowDown' || pressed === 'ArrowUp') {
    e.preventDefault()
    moveFocus(pressed === 'ArrowDown' ? 1 : -1)
  }
}
// Tab from a row leaves the menu: close it with focus back where it was opened from and
// let the key go on from there. The panel lives in <body>, so Tab inside it would
// otherwise walk out of a dialog the menu was opened in (like DropdownMenu).
function onPanelKeydown(e: KeyboardEvent) {
  if (e.key !== 'Tab' || isImeKey(e)) return
  const from = e.target
  if (from === panel.value || (from instanceof Element && from.matches('[role^="menuitem"]'))) closeAndReturn()
}

function bind(on: boolean) {
  const fn = on ? window.addEventListener : window.removeEventListener
  fn('pointerdown', onGlobalPointer as EventListener, true)
  fn('keydown', onKeydown as EventListener, true)
}

watch(
  () => [props.open, props.x, props.y] as const,
  ([open], prev) => {
    const was = !!prev?.[0]
    if (open && !was) {
      returnTo = openerFor(document.activeElement, document.body, [])
      closedByOutside = false
    }
    // Closed by an item's own handler (the consumer), an item or Esc: hand focus back while
    // the panel is still rendered, so a dialog host rendered later records `returnTo`.
    if (!open && was && !closedByOutside) returnFocus()
    if (open) place()
    if (open !== prev?.[0]) {
      bind(!!open)
      unregisterMenu?.()
      // A dialog an item opens can render before the panel's click closes the menu: while
      // open, the menu tells it its opener is `returnTo`, not the row about to unmount.
      unregisterMenu = open ? registerMenu({ panel: () => panel.value, returnTo: () => returnTo }) : null
    }
  },
  { immediate: true },
)

onBeforeUnmount(() => {
  bind(false)
  unregisterMenu?.()
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      ref="panel"
      role="menu"
      tabindex="-1"
      class="ui-popover fixed z-[100] min-w-[250px] rounded-card text-sm border border-popover-border bg-popover p-1 outline-none"
      :style="{ left: `${pos.x}px`, top: `${pos.y}px` }"
      @contextmenu.prevent
      @click="closeAndReturn"
      @keydown="onPanelKeydown"
    >
      <slot />
    </div>
  </Teleport>
</template>
