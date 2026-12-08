// Pure rules for bringing a minimized permission window back when its run asks
// something new. Kept free of Vue/Tauri imports so node --test can load it.

// True only when the head request changed to a request we have not shown yet.
// A re-sync of the same head, or an emptied queue, is not "new".
export function isNewHead(lastHead: string | null, head: string | null): boolean {
  return head !== null && head !== lastHead
}

// A new request needs the window back only when the user had minimized it.
export function shouldBringBack(isNew: boolean, minimized: boolean): boolean {
  return isNew && minimized
}

export interface RestorableWindow {
  unminimize(): Promise<void>
  show(): Promise<void>
}

// Deliberately no setFocus: the window reappears without taking focus from the
// app the user is working in.
export async function bringBackWithoutFocus(win: RestorableWindow): Promise<void> {
  await win.unminimize()
  await win.show()
}
