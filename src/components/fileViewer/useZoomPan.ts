// Zoom shared by the toolbar, the image and the PDF renderer, plus the image's
// drag-to-pan. State resets whenever a new file loads.
import { ref, type Ref } from 'vue'

export const ZOOM_MIN = 0.1
export const ZOOM_MAX = 8

export interface ZoomPan {
  zoom: Readonly<Ref<number>>
  panX: Readonly<Ref<number>>
  panY: Readonly<Ref<number>>
  panning: Readonly<Ref<boolean>>
  resetZoom: () => void
  zoomIn: () => void
  zoomOut: () => void
  zoomAt: (next: number, clientX: number, clientY: number, box: HTMLElement | null) => void
  onPanStart: (e: PointerEvent) => void
  onPanMove: (e: PointerEvent) => void
  onPanEnd: (e: PointerEvent) => void
}

export function useZoomPan(): ZoomPan {
  const zoom = ref(1)
  const panX = ref(0)
  const panY = ref(0)
  const panning = ref(false)
  let panStartX = 0
  let panStartY = 0
  let panOriginX = 0
  let panOriginY = 0

  function resetZoom() {
    zoom.value = 1
    panX.value = 0
    panY.value = 0
  }

  function clampZoom(v: number): number {
    return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v))
  }

  function setZoom(next: number) {
    const z = clampZoom(next)
    if (z === zoom.value) return
    // Recenter pan when zooming back to fit so the image doesn't drift off-screen.
    if (z <= 1) { panX.value = 0; panY.value = 0 }
    zoom.value = z
  }

  function zoomIn() { setZoom(zoom.value * 1.25) }
  function zoomOut() { setZoom(zoom.value / 1.25) }

  // Zoom keeping the image point under (clientX, clientY) fixed on screen. The
  // image is centred in its box, offset by the pan.
  function zoomAt(next: number, clientX: number, clientY: number, box: HTMLElement | null) {
    const prev = zoom.value
    setZoom(next)
    if (!box || zoom.value === prev || zoom.value <= 1) return
    const r = box.getBoundingClientRect()
    const px = clientX - (r.left + r.width / 2)
    const py = clientY - (r.top + r.height / 2)
    const k = zoom.value / prev
    panX.value = px - (px - panX.value) * k
    panY.value = py - (py - panY.value) * k
  }

  function onPanStart(e: PointerEvent) {
    if (zoom.value <= 1 || e.button !== 0) return
    e.preventDefault()
    panning.value = true
    panStartX = e.clientX
    panStartY = e.clientY
    panOriginX = panX.value
    panOriginY = panY.value
    ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
  }

  function onPanMove(e: PointerEvent) {
    if (!panning.value) return
    panX.value = panOriginX + (e.clientX - panStartX)
    panY.value = panOriginY + (e.clientY - panStartY)
  }

  function onPanEnd(e: PointerEvent) {
    if (!panning.value) return
    panning.value = false
    ;(e.currentTarget as HTMLElement).releasePointerCapture?.(e.pointerId)
  }

  return { zoom, panX, panY, panning, resetZoom, zoomIn, zoomOut, zoomAt, onPanStart, onPanMove, onPanEnd }
}
