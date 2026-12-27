// Deleting an account (Settings → Accounts: Claude, Codex, GitHub, GitLab, AWS, Azure)
// or moving an MCP server, a VPS server or a response style to the Trash: show what
// the delete changes first (src-tauri/src/impact). One nothing depends on keeps the
// plain confirm, if the caller has one. Imports only types and the pure impactPlan,
// so node --test loads it directly.
import type { ImpactPlan } from '@/lib/impactPlan'
import type { ImpactConfirmOptions, ImpactResult } from '@/composables/useImpactConfirm'
import { isImpactChanged } from './impactPlan.ts'

/** `failed`: the impact dialog already toasted the error. */
export type DeleteOutcome = 'deleted' | 'cancelled' | 'failed'

export interface DeleteDeps {
  confirmImpact: (options: ImpactConfirmOptions<void>) => Promise<ImpactResult<void>>
  preview: () => Promise<ImpactPlan>
  /** Always the fingerprint of a previewed plan, an empty one included. */
  apply: (fingerprint: string) => Promise<void>
  /** Asked before deleting something nothing depends on; none: delete without asking. */
  confirmPlain?: () => Promise<boolean>
  opLabel: string
}

function fromDialog(status: 'applied' | 'cancelled' | 'failed'): DeleteOutcome {
  return status === 'applied' ? 'deleted' : status
}

/** An error of the plain path is thrown to the caller, which toasts it. */
export async function deleteWithImpact(deps: DeleteDeps): Promise<DeleteOutcome> {
  const options: ImpactConfirmOptions<void> = {
    preview: deps.preview,
    apply: (fingerprint) => deps.apply(fingerprint),
    opLabel: deps.opLabel,
    danger: true,
  }
  const result = await deps.confirmImpact(options)
  if (result.status !== 'empty') return fromDialog(result.status)
  if (deps.confirmPlain && !(await deps.confirmPlain())) return 'cancelled'
  try {
    await deps.apply(result.fingerprint)
    return 'deleted'
  } catch (e) {
    if (!isImpactChanged(e)) throw e
  }
  // Something got linked while the user decided (another window, the phone, MCP):
  // show the new plan instead of applying it blind. Once; a second refusal is thrown.
  const again = await deps.confirmImpact(options)
  if (again.status !== 'empty') return fromDialog(again.status)
  await deps.apply(again.fingerprint)
  return 'deleted'
}
