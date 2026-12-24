// The run screen's resizable panes: the session list on the left and the side
// chat on the right. Each has its own default and limits, and both give way so
// the conversation between them keeps CENTRE_MIN. Pure so the fit is testable.
import { capPaneBounds, type PaneBounds } from './listPaneWidth.ts'

export interface PaneSpec extends PaneBounds {
  /** Remembered under `<key>.width` (useListPaneWidth). */
  key: string
  fallback: number
}

export const SESSION_LIST_PANE: PaneSpec = { key: 'run.sessionList', fallback: 272, min: 224, max: 480 }
export const SIDE_CHAT_PANE: PaneSpec = { key: 'run.sideChat', fallback: 380, min: 320, max: 640 }
/** The conversation column never gets narrower than this because of a pane. */
export const CENTRE_MIN = 480

/**
 * Most a pane may take now: the row minus the fixed parts (the agents panel),
 * the other pane and the conversation minimum. A row not measured yet (0) has
 * no limit, so the first paint shows the stored widths.
 */
export function paneRoom(rowPx: number, fixedPx: number, otherPx: number): number {
  if (rowPx <= 0) return Infinity
  return rowPx - fixedPx - otherPx - CENTRE_MIN
}

/**
 * Most a drag may make a pane now (also its handle's End and aria max). It is
 * capped by the other pane as shown (null = hidden), so it never pushes that pane.
 */
export function runPaneMax(spec: PaneBounds, rowPx: number, fixedPx: number, otherShownPx: number | null): number {
  return capPaneBounds(spec, paneRoom(rowPx, fixedPx, otherShownPx ?? 0)).max
}

/**
 * The widths to show for the preferred ones (null = the pane is hidden). What
 * does not fit is taken from the session list first, down to its minimum, then
 * from the side chat, the one being worked in. A pane's minimum wins over the
 * conversation's when both minimums do not fit.
 */
export function fitRunPanes(input: { rowPx: number; fixedPx: number; list: number | null; chat: number | null }): {
  list: number | null
  chat: number | null
} {
  let { list, chat } = input
  if (input.rowPx <= 0) return { list, chat }
  let over = (list ?? 0) + (chat ?? 0) + input.fixedPx + CENTRE_MIN - input.rowPx
  if (over > 0 && list !== null) {
    const cut = Math.min(over, Math.max(0, list - SESSION_LIST_PANE.min))
    list -= cut
    over -= cut
  }
  if (over > 0 && chat !== null) {
    chat -= Math.min(over, Math.max(0, chat - SIDE_CHAT_PANE.min))
  }
  return { list, chat }
}
