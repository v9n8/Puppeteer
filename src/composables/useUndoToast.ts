import { i18n } from '@/i18n'
import { useToast } from '@/composables/useToast'
import { createUndoable } from '@/lib/undoToast'

/** `undoable(message, undo)`: the shared "done · Undo" toast (see lib/undoToast). */
export function useUndoToast() {
  const { toast } = useToast()
  return { undoable: createUndoable({ toast, t: i18n.global.t }) }
}
