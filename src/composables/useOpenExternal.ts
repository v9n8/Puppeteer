// Opens a link / file outside the webview from a user click. A failure is logged
// (source "ignored", `context` as label) and toasted, never swallowed. Call in setup
// (useFeatureErrorToast needs pinia + router). Background / router / cleanup catches
// do not use this: nobody clicked, so nobody needs a toast.
import { useI18n } from 'vue-i18n'
import { openPath, openUrl, revealItemInDir } from '@tauri-apps/plugin-opener'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { logIgnored } from '@/lib/globalErrors'

export function useOpenExternal() {
  const { t } = useI18n()
  const { toastError } = useFeatureErrorToast()

  function onFail(context: string, summaryKey: string) {
    return (err: unknown) => {
      logIgnored(context, err)
      toastError(err, { summary: t(summaryKey) })
    }
  }

  return {
    /** A URL (https / mailto) in the OS default handler. */
    openLink: (url: string, context: string): void => { openUrl(url).catch(onFail(context, 'common.openLinkFailed')) },
    /** A file in its default app. */
    openFileInApp: (path: string, context: string): void => { openPath(path).catch(onFail(context, 'files.tree.toastOpenFailed')) },
    /** Select the file in the OS file manager. */
    revealFile: (path: string, context: string): void => { revealItemInDir(path).catch(onFail(context, 'files.tree.toastRevealFailed')) },
  }
}
