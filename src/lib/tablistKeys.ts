// Arrow / Home / End keys of a WAI-ARIA tablist (same behaviour as TrashKindTabs): the next tab
// wraps, focus follows and selects it. No Vue import, so node --test covers it.
export function nextTabIndex(count: number, current: number, key: string): number | null {
  if (count <= 0) return null
  switch (key) {
    case 'ArrowRight': return current < 0 || current >= count - 1 ? 0 : current + 1
    case 'ArrowLeft': return current <= 0 || current >= count ? count - 1 : current - 1
    case 'Home': return 0
    case 'End': return count - 1
    default: return null
  }
}

// Put on the role="tablist" element; the tabs are its direct children.
export function onTablistKeydown(e: KeyboardEvent): void {
  // Alt / Ctrl / Cmd / Shift + arrow are app or OS shortcuts; leave them alone.
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
  const list = e.currentTarget as HTMLElement | null
  if (!list) return
  const tabs = Array.from(list.querySelectorAll<HTMLElement>(':scope > [role="tab"]'))
    .filter((el) => !(el as HTMLButtonElement).disabled)
  const current = tabs.indexOf(e.target as HTMLElement)
  if (current < 0) return
  const next = nextTabIndex(tabs.length, current, e.key)
  if (next === null) return
  e.preventDefault()
  tabs[next].focus()
  tabs[next].click()
}
