import { invoke } from '@/lib/tauri'

/** Whether the run-blocking guardrail for `engine` refuses a new turn of the run right now. */
export async function runBudgetIsOver(engine: string, runId: string | null, projectId: string | null): Promise<boolean> {
  try {
    const status = await invoke<{ is_over: boolean }>('get_run_budget', { engine, runId, projectId })
    return status.is_over
  } catch {
    return false // can't determine the verdict → don't block the user
  }
}
