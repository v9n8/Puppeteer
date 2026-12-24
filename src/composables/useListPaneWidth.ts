import { ref, type Ref } from 'vue'
import { LIST_PANE_BOUNDS, capPaneBounds, clampPaneWidth, parsePaneWidth, type PaneBounds } from '@/lib/listPaneWidth'

/**
 * The remembered width of a list pane. `drag` changes it live; `commit`
 * stores it (once, on release or key) under `<key>.width`. `bounds` are the
 * pane's own limits; `cap` is the room left now, which limits a drag but never
 * rewrites what is stored.
 */
export function useListPaneWidth(key: string, fallback: number, opts: { bounds?: PaneBounds; cap?: () => number } = {}): {
  width: Ref<number>
  drag: (px: number) => void
  commit: (px: number) => void
  reset: () => void
} {
  const bounds = opts.bounds ?? LIST_PANE_BOUNDS
  const storageKey = `${key}.width`
  let stored: string | null = null
  try {
    stored = localStorage.getItem(storageKey)
  } catch {
    /* storage unavailable */
  }
  const width = ref(parsePaneWidth(stored, fallback, bounds))

  const drag = (px: number) => {
    width.value = clampPaneWidth(px, capPaneBounds(bounds, opts.cap?.() ?? Infinity))
  }
  const commit = (px: number) => {
    drag(px)
    try {
      localStorage.setItem(storageKey, String(width.value))
    } catch {
      /* storage unavailable */
    }
  }
  const reset = () => {
    width.value = clampPaneWidth(fallback, bounds)
    try {
      localStorage.removeItem(storageKey)
    } catch {
      /* storage unavailable */
    }
  }
  return { width, drag, commit, reset }
}
