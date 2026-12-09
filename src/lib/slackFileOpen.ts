// What clicking a Slack file does. A downloaded file with an executable
// extension (the backend sets isRisky) is shown in its folder rather than
// handed to the OS opener, so one click can never run it.
import type { SlackFile } from '@/stores/slackThreads'

export type SlackFileAction = 'open' | 'reveal' | 'permalink' | 'none'

export function slackFileAction(
  f: Pick<SlackFile, 'downloadStatus' | 'filePath' | 'permalink' | 'isRisky'>,
): SlackFileAction {
  if (f.downloadStatus === 'done' && f.filePath) return f.isRisky ? 'reveal' : 'open'
  return f.permalink ? 'permalink' : 'none'
}
