// After the Settings search or a `?feature=` link opens a place: waits for the
// rows (a section may mount on demand or still be loading), scrolls to the
// first, lights them for two seconds and puts the focus on the first one's
// control. A row is the visible element carrying `data-settings-id="<id>"`
// (SettingsRow `search-id`, or a Card / button).
const HIT_CLASSES = ['ring-2', 'ring-primary', 'rounded-md', 'bg-primary/10']
const HIT_MS = 2000
const MAX_FRAMES = 40

const FIRST_CONTROL = 'input, select, textarea, [role="switch"], [role="combobox"]'
// A row made only of buttons (Font, Mode, Theme…) falls back to its first button.
const FALLBACK_CONTROL = 'button'

function findRow(id: string): HTMLElement | null {
  for (const el of document.querySelectorAll<HTMLElement>(`[data-settings-id="${id}"]`)) {
    if (el.getClientRects().length > 0) return el
  }
  return null
}

let clearTimer: ReturnType<typeof setTimeout> | null = null
let lit: HTMLElement[] = []

function unlight() {
  if (clearTimer) clearTimeout(clearTimer)
  clearTimer = null
  for (const el of lit) el.classList.remove(...HIT_CLASSES)
  lit = []
}

export function revealSettingsRow(id: string): void {
  revealSettingsRows([id])
}

/**
 * Lights every row of `ids` (the Features link may name switches in several
 * groups). Waits until all are there or time runs out, then shows the ones found.
 */
export function revealSettingsRows(ids: readonly string[]): void {
  let frames = 0
  const attempt = () => {
    const found = ids.map(findRow)
    if (found.includes(null) && ++frames < MAX_FRAMES) {
      requestAnimationFrame(attempt)
      return
    }
    const rows = found.filter((el): el is HTMLElement => el !== null)
    const first = rows[0]
    if (!first) return
    first.scrollIntoView({ block: 'center', behavior: 'smooth' })
    unlight()
    for (const el of rows) el.classList.add(...HIT_CLASSES)
    lit = rows
    clearTimer = setTimeout(unlight, HIT_MS)
    const control = first.matches('button, input, select, textarea') ? first : first.querySelector<HTMLElement>(FIRST_CONTROL) ?? first.querySelector<HTMLElement>(FALLBACK_CONTROL)
    control?.focus({ preventScroll: true })
  }
  requestAnimationFrame(attempt)
}
