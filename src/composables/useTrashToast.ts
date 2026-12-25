import { i18n } from '@/i18n'
import { useToast } from '@/composables/useToast'
import { createTrashToast } from '@/lib/trashToast'

/** `movedToTrash(name, undo)` / `movedToTrashMany(count, undo)`: the toast after a delete (see lib/trashToast). */
export function useTrashToast() {
  const { toast } = useToast()
  return createTrashToast({ toast, t: i18n.global.t })
}
