// Dragging a Kanban card of the Notes frame (components/notes/NoteKanban) to another
// status column. The webview keeps native HTML5 drag for dropping files, so (like
// components/board/useBoardDrag, which is typed to the session board's runs) this runs on
// raw pointer events: a press that travels a few pixels becomes a drag, the column under
// the pointer is found from `data-kanban-status`, and the board scrolls sideways near its
// edges. The card stays put, faded; the caller draws a copy under the pointer from the
// grab point and width kept here. Esc cancels.
import { onBeforeUnmount, ref, type Ref } from 'vue'
import type { ListRow, StatusKey } from '@/lib/noteListView'

const THRESHOLD = 4
const EDGE = 56
const SCROLL_STEP = 16

export interface NoteCardDragState {
  row: ListRow
  x: number
  y: number
  /** The column under the pointer, if any. */
  over: StatusKey | null
  /** Where the card was grabbed, from its top-left corner, and its width. */
  grabX: number
  grabY: number
  width: number
}

export function useNoteCardDrag(options: {
  board: Ref<HTMLElement | null>
  /** Released over a column other than the card's own. */
  onDrop: (row: ListRow, status: StatusKey) => void
  /** The column a card is in now. */
  statusOf: (row: ListRow) => StatusKey
}) {
  const drag = ref<NoteCardDragState | null>(null)
  let press: Omit<NoteCardDragState, 'over'> | null = null
  let swallowClick = false
  let raf = 0

  function columnAt(x: number, y: number): StatusKey | null {
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>('[data-kanban-status]')
    return (el?.dataset.kanbanStatus as StatusKey | undefined) ?? null
  }

  function scrollNearEdge() {
    const board = options.board.value
    const d = drag.value
    if (!board || !d) return
    const rect = board.getBoundingClientRect()
    if (d.x < rect.left + EDGE) board.scrollLeft -= SCROLL_STEP
    else if (d.x > rect.right - EDGE) board.scrollLeft += SCROLL_STEP
    raf = requestAnimationFrame(scrollNearEdge)
  }

  function stop() {
    window.removeEventListener('pointermove', onMove)
    window.removeEventListener('pointerup', onUp)
    window.removeEventListener('pointercancel', cancel)
    window.removeEventListener('keydown', onKey, true)
    cancelAnimationFrame(raf)
    press = null
    drag.value = null
  }

  /** The click that follows a drag's release must not open the card. */
  function swallowNextClick() {
    swallowClick = true
    setTimeout(() => { swallowClick = false })
  }

  function onMove(e: PointerEvent) {
    if (!press) return
    if (!drag.value) {
      if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < THRESHOLD) return
      drag.value = { ...press, over: null }
      document.body.style.userSelect = 'none'
      raf = requestAnimationFrame(scrollNearEdge)
    }
    drag.value.x = e.clientX
    drag.value.y = e.clientY
    drag.value.over = columnAt(e.clientX, e.clientY)
  }

  function onUp(e: PointerEvent) {
    const d = drag.value
    document.body.style.userSelect = ''
    if (d) {
      swallowNextClick()
      const target = columnAt(e.clientX, e.clientY)
      if (target && target !== options.statusOf(d.row)) options.onDrop(d.row, target)
    }
    stop()
  }

  function cancel() {
    document.body.style.userSelect = ''
    if (drag.value) swallowNextClick()
    stop()
  }

  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !drag.value) return
    // Esc ends the drag only: the panel must not close with it.
    e.preventDefault()
    e.stopPropagation()
    cancel()
  }

  /** Call from `@pointerdown` on the card. */
  function onCardPointerDown(e: PointerEvent, row: ListRow) {
    if (e.button !== 0) return
    const rect = (e.currentTarget as Element | null)?.getBoundingClientRect()
    press = {
      row,
      x: e.clientX,
      y: e.clientY,
      grabX: rect ? e.clientX - rect.left : 0,
      grabY: rect ? e.clientY - rect.top : 0,
      width: rect?.width ?? 0,
    }
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', cancel)
    window.addEventListener('keydown', onKey, true)
  }

  /** True once after a drag ended: that click is not a pick. */
  function consumeClick(): boolean {
    const was = swallowClick
    swallowClick = false
    return was
  }

  onBeforeUnmount(cancel)

  return { drag, onCardPointerDown, consumeClick }
}
