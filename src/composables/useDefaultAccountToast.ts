// The toast after a deleted default account handed over to another one:
// "The default Claude account is now X". Main window only (App.vue, past the
// pop-out and session-window early returns), so it shows once however many
// windows are open; the account lists refresh on `accounts:changed` themselves.
import { onBeforeUnmount } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useToast } from '@/composables/useToast'
import { DEFAULT_CHANGED_EVENT, defaultChangedMessage, parseDefaultChanged } from '@/lib/defaultAccountChanged'

/** Long enough to read the new account's name. */
const NOTICE_MS = 8000

/** Returns the start: call it once the main window is mounted. */
export function useDefaultAccountToast(): () => Promise<void> {
  const { t } = useI18n()
  const { toast } = useToast()
  let unlisten: UnlistenFn | null = null

  function onChanged(payload: unknown) {
    const change = parseDefaultChanged(payload)
    if (!change) return
    const { key, params } = defaultChangedMessage(change)
    toast.info(t(key, params), NOTICE_MS)
  }

  onBeforeUnmount(() => unlisten?.())

  return async () => {
    try {
      unlisten = await listen(DEFAULT_CHANGED_EVENT, (event) => onChanged(event.payload))
    } catch {
      // Outside the Tauri shell (browser dev): no backend to hear.
    }
  }
}
