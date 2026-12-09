// When Esc closes the Notes panel (components/notes/NotesBrowser). Popovers and menus
// take their own Esc first (composables/useEscapeClose, ui/DropdownMenu stop it), a
// field keeps it (an input, the markdown field), a dialog or the filters drawer on top
// keeps it, and the Esc that cancels IME text is never a close. Kept free of Vue /
// DOM imports so `node --test` can load it.

export interface PanelEscKey {
  key: string
  /** The key ends an IME composition (lib/imeKey). */
  ime: boolean
  /** Something nearer the key (a field, a menu) already handled it. */
  defaultPrevented: boolean
  /** A dialog or a drawer is open over the screen. */
  modalOpen: boolean
  /** The key was pressed in a text field. */
  typing: boolean
  panelOpen: boolean
}

export function escClosesPanel(e: PanelEscKey): boolean {
  return (
    e.key === 'Escape' && e.panelOpen && !e.ime && !e.defaultPrevented && !e.modalOpen && !e.typing
  )
}

const TEXT_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT'])

/** The element takes typed text: an input, a textarea, a select or editable content (the markdown field). */
export function isTypingTarget(el: { tagName?: string; isContentEditable?: boolean } | null): boolean {
  if (!el) return false
  return el.isContentEditable === true || TEXT_TAGS.has(el.tagName ?? '')
}
