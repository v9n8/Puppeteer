// Wording shared by the Slack threads window and the composer picker: error
// codes (spec §4 / §8.3 + command codes), warnings (§8.4), job status / phase.
// Linked-session labels are composables/useSessionText.
import { useI18n } from 'vue-i18n'
import { sourceName, warningKey } from '@/lib/threadSources'
import type {
  SlackFetchStatus,
  SlackThreadProgress,
  SlackThreadSummary,
} from '@/stores/slackThreads'

export function useSlackText() {
  const { t, te } = useI18n()

  /** Human text for an error code; unknown codes fall back to the raw detail. */
  function errorText(code: string | null, detail?: string | null): string {
    const d = detail ?? ''
    if (code && te(`slackThread.errors.${code}`)) {
      return t(`slackThread.errors.${code}`, { detail: d || code })
    }
    return t('slackThread.errors.unknown', { detail: d || code || '?' })
  }

  /** A warning in the thread's own terms: Slack hints only on Slack threads. */
  function warningText(code: string, thread: { source?: string | null } = {}): string {
    const key = `slackThread.warnings.${warningKey(code, thread)}`
    return te(key) ? t(key) : code
  }

  function statusLabel(status: SlackFetchStatus): string {
    return t(`slackThread.status.${status}`)
  }

  /** "Downloading files 3/8"; without a progress event, the status alone. */
  function progressLabel(
    thread: Pick<SlackThreadSummary, 'fetchStatus'> & { source?: string | null },
    progress?: SlackThreadProgress | null,
  ): string {
    if (!progress || progress.status !== thread.fetchStatus) return statusLabel(thread.fetchStatus)
    // `{source}`: "Checking the Discord token" on a Discord thread.
    const base = t(`slackThread.phase.${progress.phase}`, { source: sourceName(thread) })
    return progress.total != null && progress.phase !== 'done'
      ? `${base} ${progress.done}/${progress.total}`
      : `${base}…`
  }

  return { errorText, warningText, statusLabel, progressLabel }
}
