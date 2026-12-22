import { nextTick } from 'vue'

type FocusDoc = Pick<Document, 'activeElement' | 'body' | 'querySelector'>

/**
 * True while a modal dialog is open (ui/Modal and the other overlays mark their
 * panel `aria-modal="true"`). Content behind it must neither take focus back nor
 * act on keys, even when the modal itself focuses nothing.
 */
export function isModalOpen(doc: Pick<Document, 'querySelector'> = document): boolean {
  return doc.querySelector('[aria-modal="true"]') !== null
}

/**
 * After the pending render, focus `target()` unless focus already moved on.
 * Meant for a menu that closes with focus inside it: the panel unmounts and focus
 * falls to <body>. The check and the focus call share one tick and run before any
 * watcher that awaits `nextTick()` in this render (rename input, PromptModal), so a
 * field that focuses itself always ends up with focus. An open modal owns the
 * keyboard even when it focuses nothing (a plain confirm), so the target behind it
 * is left alone.
 */
export function focusIfLost(target: () => { focus: () => void } | null | undefined, doc: FocusDoc = document): void {
  void nextTick(() => {
    const active = doc.activeElement
    if (active && active !== doc.body) return
    if (isModalOpen(doc)) return
    target()?.focus()
  })
}
