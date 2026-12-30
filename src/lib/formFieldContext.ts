// A FormField (ui/FormField.vue) names, describes and marks the control in its slot for screen readers:
// it provides its ids and state, and Input / Textarea / AppSelect / the pickers inject them onto the
// element that takes focus. No call site wires ids by hand, and a control outside a field gets nothing
// new. Pure, so tests cover it (same shape as settingsRowLabel).
import type { InjectionKey } from 'vue'
import { rowLabelledBy } from './settingsRowLabel.ts'

/** What a control needs from its FormField (a reactive object in FormField). */
export interface FormFieldState {
  /** Taken by the control when it has no id of its own (single-control field only). */
  controlId: string
  labelId: string
  /** The error id while there is an error, else the hint id, else undefined. */
  messageId: string | undefined
  invalid: boolean
  required: boolean
  /** Several controls: the label names the group, and no control takes an id. */
  group: boolean
}

export interface FormFieldContext {
  readonly state: FormFieldState
  /** A control given its own id reports it, so the label's `for` follows (undefined on unmount). */
  claimId(id: string | undefined): void
}

export const FORM_FIELD = Symbol('formField') as InjectionKey<FormFieldContext>

/** The control's description: the error replaces the hint. */
export function fieldMessageId(
  ids: { hintId: string; errorId: string },
  shown: { hint?: unknown; error?: unknown },
): string | undefined {
  if (shown.error) return ids.errorId
  if (shown.hint) return ids.hintId
  return undefined
}

/** Attributes a FormField adds to its control; {} outside a field. Bound after the caller's attrs:
 *  the id only when the caller gave none, the description appended to the caller's, and invalid /
 *  required only as "true" (never "false", so the control's own state is not overridden). */
export function fieldControlAttrs(
  state: FormFieldState | null | undefined,
  own: { id?: unknown; ariaDescribedby?: unknown },
): Record<string, string> {
  if (!state) return {}
  const attrs: Record<string, string> = {}
  if (!state.group && !own.id) attrs.id = state.controlId
  if (state.messageId) {
    attrs['aria-describedby'] = typeof own.ariaDescribedby === 'string' && own.ariaDescribedby
      ? `${own.ariaDescribedby} ${state.messageId}`
      : state.messageId
  }
  if (state.invalid) attrs['aria-invalid'] = 'true'
  if (state.required) attrs['aria-required'] = 'true'
  return attrs
}

/** The label id for a button control's aria-labelledby (a `<label for>` does not beat its aria-label);
 *  undefined outside a field, in a group, or when the control has its own name. */
export function fieldLabelledBy(
  state: FormFieldState | null | undefined,
  own: { ariaLabel?: unknown; ariaLabelledby?: unknown },
): string | undefined {
  return rowLabelledBy(state && !state.group ? state.labelId : null, own)
}
