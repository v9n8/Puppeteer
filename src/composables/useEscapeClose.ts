// Close a popover on Escape WITHOUT also closing the dialog it sits in.
//
// Modal (and Drawer) close on a window `keydown` Escape listener, and radix-vue
// popovers listen on window too — so a single Escape would dismiss both. While any
// popover is open, ONE shared listener runs in the CAPTURE phase (ahead of every
// bubble listener), closes only the newest open popover (lib/escapeLayers: a list
// inside a popover goes first) and stops the event there. A dialog opened after
// that popover is left to take the Escape itself.
// The Esc that cancels IME text (e.g. in the popover's search field) is left alone.
import { onBeforeUnmount, watch, type Ref } from 'vue'
import { isImeKey } from '@/lib/imeKey'
import { closeTopEscapeLayer, hasEscapeLayer, pushEscapeLayer, removeEscapeLayer } from '@/lib/escapeLayers'

// Shared, not one per popover: the top is read once per key, so a list this key
// closes cannot pass the same key on to the popover under it.
function onKey(e: KeyboardEvent) {
  if (e.key !== 'Escape' || isImeKey(e)) return
  if (closeTopEscapeLayer()) e.stopPropagation()
}

export function useEscapeClose(open: Ref<boolean>) {
  const id = Symbol('escape-layer')
  function leave() {
    removeEscapeLayer(id)
    if (!hasEscapeLayer()) window.removeEventListener('keydown', onKey, true)
  }
  watch(open, (v) => {
    if (!v) return leave()
    pushEscapeLayer(id, () => { open.value = false })
    // The same function in the same phase is added only once.
    window.addEventListener('keydown', onKey, true)
  })
  onBeforeUnmount(leave)
}
