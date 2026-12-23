import { invoke } from '@/lib/tauri'
import type { RunBudgetStatus } from '@/lib/queueWatch'

/** Whether the run-blocking guardrail for `engine` refuses a new turn of the run right now. */
export async function runBudgetIsOver(engine: string, runId: string | null, projectId: string | null): Promise<boolean> {
  try {
    const status = await invoke<{ is_over: boolean }>('get_run_budget', { engine, runId, projectId })
    return status.is_over
  } catch {
    return false // can't determine the verdict → don't block the user
  }
}

/** The guard's verdict for the run with the reset of the window it found over (SE-15); null when it can't tell. */
export async function runBudgetStatus(engine: string, runId: string | null, projectId: string | null): Promise<RunBudgetStatus | null> {
  try {
    return await invoke<RunBudgetStatus>('get_run_budget', { engine, runId, projectId })
  } catch (e) {
    console.warn('[runBudget] budget read failed', e)
    return null
  }
}
