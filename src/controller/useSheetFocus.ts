/**
 * Focus for the phone's bottom sheets (ThemeSheet, PushSheet): moving focus into
 * the sheet tells a screen reader a dialog opened, and closing puts it back on the
 * button that opened it. The opener / return rules are lib/dialogFocus, shared
 * with the desktop's ui/Modal.
 */
import { onBeforeUnmount, onMounted, type Ref } from 'vue'
import { trackDialogFocus } from '../lib/dialogFocus.ts'

/** Call once in a sheet's setup; `panel` is the template ref of its `role="dialog"` element. */
export function useSheetFocus(panel: Ref<HTMLElement | null>): void {
  // Not pushed to lib/modalStack: nothing on the phone reads it (no desktop Esc order).
  const focus = trackDialogFocus(Symbol('sheet'), () => panel.value)
  // Setup runs before the sheet renders, so focus is still on its opener.
  focus.opened()
  onMounted(() => panel.value?.focus({ preventScroll: true }))
  // The parent's `v-if` unmounts the sheet on every close path (Close, backdrop tap).
  onBeforeUnmount(focus.closed)
}
