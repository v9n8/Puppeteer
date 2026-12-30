// Which stack slot a new permission window takes, and where that slot sits on the
// monitor. Kept free of Vue/Tauri imports so node --test can load it.

export const PERMISSION_WINDOW_WIDTH = 460
// Cap the panel height so it doesn't stretch the full height of a large external
// monitor — the prompt content is short, so a side panel this tall is plenty.
export const PERMISSION_WINDOW_MAX_HEIGHT = 720
// The window can't be shorter, so a lower row stops shrinking here.
export const PERMISSION_WINDOW_MIN_HEIGHT = 320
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
 * later windows off the monitor (or on the neighbouring one). A row that would run
 * past the bottom is made shorter instead, and only one that can't get shorter
 * steps left.
 */
export function permissionWindowPlacement(
  slot: number,
  monitor: { x: number; y: number; width: number; height: number },
): { x: number; y: number; height: number } {
  const height0 = Math.round(
    Math.min(monitor.height - DOCK_MARGIN * 2, PERMISSION_WINDOW_MAX_HEIGHT),
  )
  const dockX = Math.round(monitor.x + monitor.width - PERMISSION_WINDOW_WIDTH - DOCK_MARGIN)
  const dockY = Math.round(monitor.y + (monitor.height - height0) / 2)
  const step = PERMISSION_WINDOW_WIDTH + STACK_GAP
  // At least one column, so a monitor too narrow for one still gets a layout.
  const capacity = Math.max(
    1,
    1 + Math.floor((monitor.width - DOCK_MARGIN - PERMISSION_WINDOW_WIDTH) / step),
  )
  const col = slot % capacity
  const row = Math.floor(slot / capacity)
  const x = dockX - col * step
  // floor / ceil keep y and the bottom a whole pixel inside fractional logical
  // bounds; the top bound wins if they ever cross, so a window never starts above
  // the monitor.
  const bottom = Math.floor(monitor.y + monitor.height)
  const minY = Math.ceil(monitor.y)
  // A tiny monitor's window is already shorter than the minimum; keep it as is.
  const shortest = Math.min(PERMISSION_WINDOW_MIN_HEIGHT, height0)
  // Lowest y where the shortest window still ends on the monitor.
  const lastY = bottom - shortest
  const want = dockY + row * ROW_STEP
  if (want <= lastY) {
    // Clamping every lower row to one y put windows exactly on each other; a
    // shorter window keeps the row step (the title bar below stays visible) and
    // its buttons on the monitor.
    const y = Math.max(minY, want)
    return { x, y, height: Math.min(height0, bottom - y) }
  }
  // Even the shortest window doesn't fit lower: hold y and step left per row past
  // the last that fit, so these windows don't sit on each other either. Never left
  // of the monitor, and a column already starting left of it stays where it was.
  const k = Math.ceil((want - lastY) / ROW_STEP)
  return {
    x: Math.max(Math.min(x, Math.ceil(monitor.x)), x - k * ROW_STEP),
    y: Math.max(minY, lastY),
    height: shortest,
  }
}
