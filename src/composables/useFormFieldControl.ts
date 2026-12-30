// The control side of a FormField (lib/formFieldContext): Input, Textarea, AppSelect and the pickers
// call this and bind `fieldAttrs` after the caller's attrs on the element that takes focus.
import { computed, inject, onBeforeUnmount } from 'vue'
import { FORM_FIELD, fieldControlAttrs } from '@/lib/formFieldContext'

export function useFormFieldControl(attrs: Record<string, unknown>) {
  const field = inject(FORM_FIELD, null)
  // Read once at setup: a caller id that changes later is not followed (no call site does that).
  const ownId = typeof attrs.id === 'string' && attrs.id ? attrs.id : undefined
  if (field && ownId && !field.state.group) {
    field.claimId(ownId)
    onBeforeUnmount(() => field.claimId(undefined))
  }
  const fieldAttrs = computed(() =>
    fieldControlAttrs(field?.state, { id: attrs.id, ariaDescribedby: attrs['aria-describedby'] }),
  )
  const fieldInvalid = computed(() => !!field?.state.invalid)
  return { field, fieldAttrs, fieldInvalid }
}
