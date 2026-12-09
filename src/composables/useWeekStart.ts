// The week start every calendar reads, so a setting only has to change this file.
import { computed, type ComputedRef } from 'vue'
import { DEFAULT_WEEK_START, type WeekStart } from '@/lib/weekStart'

export function useWeekStart(): ComputedRef<WeekStart> {
  return computed(() => DEFAULT_WEEK_START)
}
