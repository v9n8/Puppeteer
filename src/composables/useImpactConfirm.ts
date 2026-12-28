// Shows what an operation will change before it runs (src-tauri/src/impact),
// then applies exactly that. One <ImpactConfirmDialog> host (mounted in App.vue)
// reads this shared state.
//
//   const { confirmImpact } = useImpactConfirm()
//   const r = await confirmImpact({
//     preview: () => invoke<ImpactPlan>('preview_<op>', { id }),
//     apply: (fingerprint) => invoke('<op>', { id, expectedFingerprint: fingerprint }),
//     opLabel: t('…'), danger: true,
//   })
//   if (r.status === 'empty') { /* nothing depends on it: keep the old confirm, then write
//     with expectedFingerprint: r.fingerprint (lib/accountDelete does it for a delete) */ }
//
// The composable toasts a failure itself (`failed`): callers must not toast again.
import { reactive } from 'vue'
import { useToast } from '@/composables/useToast'
import { i18n } from '@/i18n'
import { backendErrorText } from '@/lib/backendError'
import { errorText, isEmpty, isImpactChanged, type ImpactAppliedPayload, type ImpactPlan } from '@/lib/impactPlan'

export interface ImpactConfirmOptions<T> {
  preview: () => Promise<ImpactPlan>
  apply: (fingerprint: string) => Promise<T>
  /** Shown before the target in the title: "<opLabel>: <target_label>". */
  opLabel: string
  /** Red Agree button, for an operation that removes something. */
  danger?: boolean
}

export type ImpactResult<T> =
  | { status: 'applied'; result: T }
  | { status: 'cancelled' }
  /** `fingerprint`: send it with the plain write, so a plan that grew since the preview is refused. */
  | { status: 'empty'; fingerprint: string }
  | { status: 'failed'; error: string }

interface ImpactState {
  open: boolean
  /** 'view' = a read-only list of what another origin already changed: only Close. */
  mode: 'confirm' | 'view'
  plan: ImpactPlan | null
  opLabel: string
  danger: boolean
  /** Apply (or the re-preview) is running: buttons and Esc are off. */
  busy: boolean
  /** The plan was previewed again after `impact_changed`. */
  changed: boolean
}

const state = reactive<ImpactState>({
  open: false,
  mode: 'confirm',
  plan: null,
  opLabel: '',
  danger: false,
  busy: false,
  changed: false,
})

// True from confirmImpact() entry (its preview included) until it resolves, so a
// second operation cannot replace a plan the user is reading.
let active = false
let resolver: ((r: ImpactResult<unknown>) => void) | null = null
let current: ImpactConfirmOptions<unknown> | null = null
let retried = false

function openWith(plan: ImpactPlan, mode: ImpactState['mode'], opLabel: string, danger: boolean) {
  state.plan = plan
  state.mode = mode
  state.opLabel = opLabel
  state.danger = danger
  state.busy = false
  state.changed = false
  state.open = true
}

function finish(result: ImpactResult<unknown>) {
  state.open = false
  state.busy = false
  const resolve = resolver
  resolver = null
  current = null
  active = false
  resolve?.(result)
}

function fail(e: unknown): ImpactResult<never> {
  const error = errorText(e)
  const t = i18n.global.t
  useToast().toast.error(t('errors.impact.failed'), undefined, undefined, backendErrorText(error, t))
  return { status: 'failed', error }
}

async function confirmImpact<T>(options: ImpactConfirmOptions<T>): Promise<ImpactResult<T>> {
  if (active || state.open) {
    console.warn('impact confirm: another dialog is open, not showing', options.opLabel)
    return { status: 'cancelled' }
  }
  active = true
  let plan: ImpactPlan
  try {
    plan = await options.preview()
  } catch (e) {
    active = false
    return fail(e)
  }
  if (isEmpty(plan)) {
    active = false
    return { status: 'empty', fingerprint: plan.fingerprint }
  }
  retried = false
  current = options as ImpactConfirmOptions<unknown>
  openWith(plan, 'confirm', options.opLabel, options.danger ?? false)
  return new Promise<ImpactResult<T>>((resolve) => {
    resolver = resolve as (r: ImpactResult<unknown>) => void
  })
}

async function agree(): Promise<void> {
  const options = current
  const plan = state.plan
  if (!state.open || state.busy || state.mode === 'view' || !options || !plan || plan.blocked) return
  state.busy = true
  try {
    finish({ status: 'applied', result: await options.apply(plan.fingerprint) })
  } catch (e) {
    if (!isImpactChanged(e) || retried) {
      finish(fail(e))
      return
    }
    // Something changed since the preview (another window, a run that started):
    // show the new plan once instead of applying blind.
    retried = true
    try {
      state.plan = await options.preview()
    } catch (previewError) {
      finish(fail(previewError))
      return
    }
    state.changed = true
    state.busy = false
  }
}

function cancel() {
  if (!state.open || state.busy) return
  if (state.mode === 'view') {
    state.open = false
    return
  }
  finish({ status: 'cancelled' })
}

/** Read-only list of what an operation from elsewhere (phone, MCP…) already changed. */
function showAppliedImpact(payload: ImpactAppliedPayload, opLabel: string) {
  if (active || state.open) {
    console.warn('impact confirm: a dialog is open, not showing the applied list', payload.op)
    return
  }
  const plan: ImpactPlan = {
    op: payload.op,
    target_label: payload.target_label,
    items: payload.items,
    blocked: false,
    fingerprint: '',
    restore_note: false,
  }
  openWith(plan, 'view', opLabel, false)
}

export function useImpactConfirm() {
  return { state, confirmImpact, showAppliedImpact, agree, cancel }
}
