// Which stack slot a new permission window takes. Kept free of Vue/Tauri imports
// so node --test can load it.

// The smallest slot no window holds. Counting the open windows instead would put a
// run that asks again right on top of a window still standing in that slot.
export function firstFreeSlot(used: Iterable<number>): number {
  const taken = new Set(used)
  let slot = 0
  while (taken.has(slot)) slot++
  return slot
}
