// The "Next: …, then …" line of the schedule editor: the next two slots of the timing
// being edited, from the backend (`preview_schedule`, the same formula the runner uses).
// Asked once typing stops, only for a timing that would save; an answer for an older
// timing is dropped, and a failed call hides the line (the field error says why).
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useTimeoutFn } from '@vueuse/core'
import { invoke } from '@/lib/tauri'
import { WEEKDAY_KEYS } from '@/lib/calendarGrid'
import { CMD_PREVIEW_SCHEDULE, timingFromForm, whenError, type ScheduleForm, type Timing } from '@/lib/schedules'
import { PREVIEW_DEBOUNCE_MS, latestOnly, previewLine } from '@/lib/scheduleWhen'

export function useSchedulePreview(form: () => ScheduleForm) {
  const { t } = useI18n()
  /** The next slots (RFC 3339); null = no line. */
  const slots = ref<string[] | null>(null)
  const calls = latestOnly()

  // As text, so an edit that ends on the same timing asks nothing again; exactly what Save sends.
  const request = computed(() => (whenError(form()) ? null : JSON.stringify(timingFromForm(form()))))

  async function load() {
    const timing = request.value
    if (!timing) return
    const mine = calls.start()
    try {
      const next = await invoke<string[]>(CMD_PREVIEW_SCHEDULE, { timing: JSON.parse(timing) as Timing, count: 2 })
      if (calls.isCurrent(mine)) slots.value = next
    } catch (e) {
      if (!calls.isCurrent(mine)) return
      slots.value = null
      console.warn('schedule preview failed for', timing, e)
    }
  }

  const timer = useTimeoutFn(() => void load(), PREVIEW_DEBOUNCE_MS, { immediate: false })
  watch(
    request,
    (timing) => {
      // Every change: an answer for the timing before it is dropped, also during the next debounce.
      calls.invalidate()
      if (timing) return timer.start()
      timer.stop()
      slots.value = null
    },
    { immediate: true },
  )
  // Closed meanwhile: a late answer has nowhere to go.
  onScopeDispose(calls.invalidate)

  return computed(() => {
    if (!slots.value) return null
    const { key, params } = previewLine(slots.value, (day) => t(`dateTimePicker.weekdays.${WEEKDAY_KEYS[day]}`))
    return t(`schedules.when.preview.${key}`, params)
  })
}
