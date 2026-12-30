// App-wide toast notifications. A single <ToastHost> (mounted in App.vue)
// renders the shared queue; any component triggers one via `useToast()`:
//
//   import { useToast } from '@/composables/useToast'
//   const { toast } = useToast()
//   toast.success('Saved')
//   toast.error(summary, undefined, undefined, backendErrorText(e, t))
//
// Mirrors the useConfirm pattern (shared reactive state + one host) so toast
// styling/behaviour lives in exactly one place and stays consistent everywhere.
import { reactive } from 'vue'

export type ToastVariant = 'success' | 'error' | 'info'

/** A button on the toast; pressing it runs `run` and closes the toast. */
export interface ToastAction {
  label: string
  run: () => void
}

export interface ToastItem {
  id: number
  message: string
  variant: ToastVariant
  action?: ToastAction
  /** A smaller second line under `message`: raw error text, or a hint. */
  detail?: string
}

const state = reactive<{ items: ToastItem[] }>({ items: [] })
// `handle === null` means paused (pointer or focus on the toast); `remaining` is
// what is left of the duration so a resume does not restart the full countdown.
interface ToastTimer {
  handle: ReturnType<typeof setTimeout> | null
  remaining: number
  startedAt: number
}

const timers = new Map<number, ToastTimer>()
let seq = 0

function dismiss(id: number) {
  const i = state.items.findIndex((t) => t.id === id)
  if (i >= 0) state.items.splice(i, 1)
  const timer = timers.get(id)
  if (timer) {
    if (timer.handle !== null) clearTimeout(timer.handle)
    timers.delete(id)
  }
}

function pause(id: number) {
  const timer = timers.get(id)
  if (!timer || timer.handle === null) return
  clearTimeout(timer.handle)
  timer.handle = null
  timer.remaining = Math.max(0, timer.remaining - (Date.now() - timer.startedAt))
}

function resume(id: number) {
  const timer = timers.get(id)
  if (!timer || timer.handle !== null) return
  timer.startedAt = Date.now()
  timer.handle = setTimeout(() => dismiss(id), timer.remaining)
}

function show(message: string, variant: ToastVariant, duration: number, action?: ToastAction, detail?: string): number {
  const id = ++seq
  state.items.push({ id, message, variant, action, detail })
  if (duration > 0) {
    timers.set(id, { handle: setTimeout(() => dismiss(id), duration), remaining: duration, startedAt: Date.now() })
  }
  return id
}

// Errors stay long enough to read and copy; a shorter caller duration is raised
// to this floor (0 still means "never auto-close").
export const ERROR_TOAST_MIN_MS = 8000

const toast = {
  show: (message: string, variant: ToastVariant = 'info', duration = 2500) =>
    show(message, variant, duration),
  success: (message: string, duration = 2500, action?: ToastAction, detail?: string) =>
    show(message, 'success', duration, action, detail),
  error: (message: string, duration = ERROR_TOAST_MIN_MS, action?: ToastAction, detail?: string) =>
    show(message, 'error', duration > 0 ? Math.max(duration, ERROR_TOAST_MIN_MS) : duration, action, detail),
  info: (message: string, duration = 2500, action?: ToastAction) => show(message, 'info', duration, action),
}

export function useToast() {
  return { state, toast, dismiss, pause, resume }
}
