// The one-time notice that an older data folder (a legacy `data.db`) still exists
// beside the home root this install is pinned to. Informational only: nothing is
// merged or deleted. The backend keeps it until taken (`take_data_root_notice`)
// and then marks it seen on disk, so it shows once, not on every start. Main
// window only (App.vue, next to the routing notice).
import { useI18n } from 'vue-i18n'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'

interface DataRootNotice {
  legacy_dir: string
  home_root: string
}

/** Long enough to read two paths. */
const NOTICE_MS = 12000

/** Returns the start: call it once the main window is mounted. */
export function useDataRootNotice(): () => Promise<void> {
  const { t } = useI18n()
  const { toast } = useToast()

  return async () => {
    let notice: DataRootNotice | null
    try {
      notice = await invoke<DataRootNotice | null>('take_data_root_notice')
    } catch (e) {
      console.warn('[data-root] take_data_root_notice failed', e)
      return
    }
    if (!notice) return
    toast.info(t('storageCleanup.dataRootNotice.legacyBeside', { legacy: notice.legacy_dir, home: notice.home_root }), NOTICE_MS)
  }
}
