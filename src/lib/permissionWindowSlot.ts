// Which stack slot a new permission window takes, and where that slot sits on the
// monitor. Kept free of Vue/Tauri imports so node --test can load it.

export const PERMISSION_WINDOW_WIDTH = 460
// Cap the panel height so it doesn't stretch the full height of a large external
// monitor — the prompt content is short, so a side panel this tall is plenty.
export const PERMISSION_WINDOW_MAX_HEIGHT = 720
// Gap between stacked permission windows when more than one is open at once.
export const STACK_GAP = 12
// Space kept between the docked window and the monitor's right / top / bottom edge.
export const DOCK_MARGIN = 24
// How much lower each wrapped row sits: the title bar of the window underneath stays
// visible, and its buttons are not right under the ones of the window on top.
export const ROW_STEP = 40

// The smallest slot no window holds. Counting the open windows instead would put a
// run that asks again right on top of a window still standing in that slot.
export function firstFreeSlot(used: Iterable<number>): number {
  const taken = new Set(used)
  let slot = 0
  while (taken.has(slot)) slot++
  return slot
}

/**
 * Logical x / y (and height) of the window in `slot` on `monitor` (logical px).
 * Slots fill the right edge leftward as far as whole windows fit, then wrap into
 * rows lower down on the same monitor — stacking leftward without limit put the
 * later windows off the monitor (or on the neighbouring one).
 */
export function permissionWindowPlacement(
  slot: number,
  monitor: { x: number; y: number; width: number; height: number },
): { x: number; y: number; height: number } {
  const height = Math.round(
    Math.min(monitor.height - DOCK_MARGIN * 2, PERMISSION_WINDOW_MAX_HEIGHT),
  )
  const dockX = Math.round(monitor.x + monitor.width - PERMISSION_WINDOW_WIDTH - DOCK_MARGIN)
  const dockY = Math.round(monitor.y + (monitor.height - height) / 2)
  const step = PERMISSION_WINDOW_WIDTH + STACK_GAP
  // At least one column, so a monitor too narrow for one still gets a layout.
  const capacity = Math.max(
    1,
    1 + Math.floor((monitor.width - DOCK_MARGIN - PERMISSION_WINDOW_WIDTH) / step),
  )
  const col = slot % capacity
  const row = Math.floor(slot / capacity)
  // floor / ceil keep y a whole pixel inside fractional logical bounds; the top
  // bound wins if the two ever cross, so a window never starts above the monitor.
  const maxY = Math.floor(monitor.y + monitor.height - height)
  const minY = Math.ceil(monitor.y)
  const y = Math.max(minY, Math.min(dockY + row * ROW_STEP, maxY))
  return { x: dockX - col * step, y, height }
}
