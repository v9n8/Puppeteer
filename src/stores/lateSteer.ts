import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { i18n } from '@/i18n'
import { useToast } from '@/composables/useToast'
import { useMessageQueueStore } from './messageQueue'

/**
 * The backend delivered a steer of `runId` after its answer had timed out
 * (`run:steer_late:{id}`): the engine runs it, so its held chip goes and it is
 * not sent twice. The live-runs store attaches this with the run's other
 * listeners, so a run not on screen is covered too. The run log says so either
 * way; the window whose write withdrew the chip also tells.
 */
export function listenLateSteer(runId: string): Promise<UnlistenFn> {
  return listen<{ steer_id?: unknown }>(`run:steer_late:${runId}`, (event) => {
    const steerId = event.payload?.steer_id
    if (typeof steerId !== 'string') return
    if (useMessageQueueStore().withdrawSteer(runId, steerId)) useToast().toast.info(i18n.global.t('run.steerDeliveredLate'))
  })
}
