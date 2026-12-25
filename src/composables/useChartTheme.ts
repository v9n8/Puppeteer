import { onBeforeUnmount, onMounted, shallowRef, type Ref } from 'vue'
import { chartTheme, sameChartTheme, type ChartTheme } from '@/lib/chartTheme'

/**
 * Chart text colours / size from the current theme; follows dark mode (`class`), the colour
 * theme (`data-theme`) and the app text size (`--app-text-scale` in `style`) on `<html>`.
 */
export function useChartTheme(): Ref<ChartTheme> {
  const root = document.documentElement
  const read = (): ChartTheme => {
    const cs = getComputedStyle(root)
    return chartTheme((name) => cs.getPropertyValue(name), cs.getPropertyValue('--app-text-scale'))
  }
  const theme = shallowRef(read())
  let observer: MutationObserver | null = null
  onMounted(() => {
    observer = new MutationObserver(() => {
      const next = read()
      if (!sameChartTheme(next, theme.value)) theme.value = next
    })
    observer.observe(root, { attributes: true, attributeFilter: ['class', 'data-theme', 'style'] })
  })
  onBeforeUnmount(() => observer?.disconnect())
  return theme
}
