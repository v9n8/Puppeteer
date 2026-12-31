import { onActivated, onBeforeUnmount, onDeactivated, onMounted } from 'vue'
import { calendarKeyAction, type CalendarKeyAction } from '@/lib/calendarNow'

/**
 * Calendar shortcuts on `window`. The listener is also dropped while the view is
 * cached by <KeepAlive>, so the keys never fire from another screen. `run` returns
 * false for a key it left alone (an Esc with nothing to go back from), which then
 * keeps its default.
 */
export function useCalendarKeys(run: (action: CalendarKeyAction) => boolean | void) {
  function onKeydown(e: KeyboardEvent) {
    const action = calendarKeyAction(e)
    if (!action) return
    if (run(action) !== false) e.preventDefault()
  }
  const attach = () => window.addEventListener('keydown', onKeydown)
  const detach = () => window.removeEventListener('keydown', onKeydown)
  onMounted(attach)
  onActivated(attach)
  onDeactivated(detach)
  onBeforeUnmount(detach)
}
