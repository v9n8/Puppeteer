// Deleting a Claude / Codex account (Settings → Accounts): show what the delete
// changes first (src-tauri/src/commands/account_delete_impact.rs). An account
// nothing depends on keeps the plain confirm. Type-only imports, so node --test
// loads it directly.
import type { ImpactPlan } from '@/lib/impactPlan'
import type { ImpactConfirmOptions, ImpactResult } from '@/composables/useImpactConfirm'

/** `failed`: the impact dialog already toasted the error. */
export type DeleteOutcome = 'deleted' | 'cancelled' | 'failed'

export interface DeleteDeps {
  confirmImpact: (options: ImpactConfirmOptions<void>) => Promise<ImpactResult<void>>
  preview: () => Promise<ImpactPlan>
  /** `fingerprint` null: no plan was shown, the backend does not check it. */
  apply: (fingerprint: string | null) => Promise<void>
  confirmPlain: () => Promise<boolean>
  opLabel: string
}

/** An error of the plain path is thrown to the caller, which toasts it. */
export async function deleteWithImpact(deps: DeleteDeps): Promise<DeleteOutcome> {
  const result = await deps.confirmImpact({
    preview: deps.preview,
    apply: (fingerprint) => deps.apply(fingerprint),
    opLabel: deps.opLabel,
    danger: true,
  })
  switch (result.status) {
    case 'applied': return 'deleted'
    case 'cancelled': return 'cancelled'
    case 'failed': return 'failed'
    case 'empty':
      if (!(await deps.confirmPlain())) return 'cancelled'
      await deps.apply(null)
      return 'deleted'
  }
}
