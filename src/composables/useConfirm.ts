// Promise-based confirm dialog to replace the browser-native `confirm()`.
// A single <ConfirmModal> host (mounted in App.vue) reads this shared state and
// resolves the pending promise. Callers await the boolean, exactly like
// `confirm()`:
//
//   import { useConfirm } from '@/composables/useConfirm'
//   const { confirm } = useConfirm()
//   if (!(await confirm('Delete this?'))) return
//
// `choose()` adds a second action (`altLabel`) and resolves with which button
// was pressed, or null on cancel. `notify()` shows a message with a single
// Close button (nothing to decide).
import { reactive } from 'vue'

export interface ConfirmOptions {
  /** Header text. */
  title?: string
  /** Body text; `\n` renders as line breaks. */
  message: string
  /** Confirm-button label. */
  confirmLabel?: string
  /** Cancel-button label. */
  cancelLabel?: string
  /** Confirm-button style. `destructive` (default) is red for delete actions. */
  variant?: 'destructive' | 'primary'
  /** Focus the Cancel button on open, so Enter takes the safe choice (off by default). */
  focusCancel?: boolean
  /** Focus the confirm button on open, so Enter confirms (off by default; for a choice that changes nothing). */
  focusConfirm?: boolean
  /** Lists shown under the message, already translated by the caller (none by default). */
  details?: ConfirmDetailGroup[]
}

/** One titled block of the details list, e.g. one settings file. */
export interface ConfirmDetailGroup {
  title: string
  sections: { label: string; hint?: string; items: { text: string; warn?: string }[]; more?: string }[]
}

export interface ChoiceOptions extends ConfirmOptions {
  /** Label of the second action, shown between Cancel and Confirm. */
  altLabel: string
}

export type ConfirmChoice = 'confirm' | 'alt' | null

interface ConfirmState extends Required<ConfirmOptions> {
  open: boolean
  /** '' = no second action. */
  altLabel: string
  /** A notice: only the confirm button (labelled Close), no Cancel. */
  single: boolean
}

const state = reactive<ConfirmState>({
  open: false,
  // '' = the host (ConfirmModal) fills in the translated default.
  title: '',
  message: '',
  confirmLabel: '',
  cancelLabel: '',
  variant: 'destructive',
  focusCancel: false,
  focusConfirm: false,
  details: [],
  altLabel: '',
  single: false,
})

let resolver: ((value: ConfirmChoice) => void) | null = null

function openDialog(opts: ConfirmOptions, altLabel: string, single = false): Promise<ConfirmChoice> {
  // If a dialog is already pending, cancel it before opening the new one.
  resolver?.(null)

  state.title = opts.title ?? ''
  state.message = opts.message
  state.confirmLabel = opts.confirmLabel ?? ''
  state.cancelLabel = opts.cancelLabel ?? ''
  state.variant = opts.variant ?? 'destructive'
  state.focusCancel = opts.focusCancel ?? false
  state.focusConfirm = opts.focusConfirm ?? false
  state.details = opts.details ?? []
  state.altLabel = altLabel
  state.single = single
  state.open = true

  return new Promise<ConfirmChoice>((resolve) => {
    resolver = resolve
  })
}

function confirm(options: ConfirmOptions | string): Promise<boolean> {
  const opts = typeof options === 'string' ? { message: options } : options
  return openDialog(opts, '').then((value) => value === 'confirm')
}

function choose(options: ChoiceOptions): Promise<ConfirmChoice> {
  return openDialog(options, options.altLabel)
}

function notify(options: Omit<ConfirmOptions, 'cancelLabel'> & { closeLabel: string }): Promise<void> {
  return openDialog({ ...options, confirmLabel: options.closeLabel }, '', true).then(() => undefined)
}

function respond(value: ConfirmChoice) {
  if (!state.open) return
  state.open = false
  resolver?.(value)
  resolver = null
}

export function useConfirm() {
  return { state, confirm, choose, notify, respond }
}
