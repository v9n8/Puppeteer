// A "my default" for a set of view values (the Notes rail; the table columns reuse it):
// Reset goes back to the user's own default, else the original one; Set as default keeps
// the current values; Clear my default drops it and goes back to the original. The
// default is read once (it survives a restart through `read` / `write`, localStorage);
// the caller shows the toasts.
import { computed, ref, type Ref } from 'vue'
import { defaultButtons } from '@/lib/noteRail'

export interface SavedDefaultOptions<T> {
  /** The original default. */
  factory: T
  /** The values in force, as a fresh copy. */
  current: Readonly<Ref<T>>
  read: () => T | null
  /** null removes the stored default. */
  write: (v: T | null) => void
  same: (a: T, b: T) => boolean
  /** Put `v` in force. */
  apply: (v: T) => void
}

export function useSavedDefault<T>(o: SavedDefaultOptions<T>) {
  const mine = ref(o.read()) as Ref<T | null>

  const buttons = computed(() => defaultButtons(o.current.value, mine.value, o.factory, o.same))

  function reset() {
    o.apply(mine.value ?? o.factory)
  }

  function save() {
    mine.value = o.current.value
    o.write(mine.value)
  }

  function forget() {
    mine.value = null
    o.write(null)
    o.apply(o.factory)
  }

  return { buttons, reset, save, forget }
}
