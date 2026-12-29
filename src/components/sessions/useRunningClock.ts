// A 1 s clock for one component, running only while `ticking()` is true and
// pausing while the window is hidden (lib/visibleInterval). Its `now` is local
// to the component, so each tick re-renders only that component: a card inside
// the run log's v-memo updates without the log rendering again.
import { onBeforeUnmount, ref, watch, type Ref } from 'vue'
import { visibleInterval } from '@/lib/visibleInterval'

export function useRunningClock(ticking: () => boolean): Ref<number> {
  const now = ref(Date.now())
  let stopTimer: (() => void) | null = null
  const stopClock = () => {
    stopTimer?.()
    stopTimer = null
  }
  watch(
    ticking,
    (on) => {
      stopClock()
      if (!on) return
      now.value = Date.now()
      stopTimer = visibleInterval(() => { now.value = Date.now() }, 1000)
    },
    { immediate: true },
  )
  onBeforeUnmount(stopClock)
  return now
}
