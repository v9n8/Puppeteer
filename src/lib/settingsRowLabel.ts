// A Settings row's label names the control in its slot for screen readers: SettingsRow provides the
// label's id, Input / AppSelect / ToggleSwitch inject it into aria-labelledby. One change covers every
// row, and a row added later is named too. Pure, so tests cover it.
import type { InjectionKey } from 'vue'

/** Id of the enclosing SettingsRow's label. */
export const SETTINGS_ROW_LABEL = Symbol('settingsRowLabel') as InjectionKey<string>

/** The row label id for a control's aria-labelledby, or undefined when the control sits outside a row
 *  or already has its own name (an empty aria-label is no name). */
export function rowLabelledBy(
  rowLabelId: string | null | undefined,
  own: { ariaLabel?: unknown; ariaLabelledby?: unknown },
): string | undefined {
  if (!rowLabelId || own.ariaLabel || own.ariaLabelledby) return undefined
  return rowLabelId
}
