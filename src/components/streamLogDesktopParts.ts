// The desktop app's side of streamLogDesktop.ts. Imported only by src/main.ts,
// so the phone controller's bundle never pulls these Tauri-bound modules in.
import { convertFileSrc } from '@/lib/tauri'
import { cachedLogPath } from '@/lib/runAssets'
import { openSentRunRef } from '@/lib/sentRunRefOpen'
import { useRunsStore } from '@/stores/runs'
import FileLinkMenu from './FileLinkMenu.vue'
import BashLiveOutput from './sessions/BashLiveOutput.vue'
import WorkerResultCardsDesktop from './conductor/WorkerResultCardsDesktop.vue'
import MessageFullscreen from './sessions/MessageFullscreen.vue'
import OpenAccountsButton from './sessions/OpenAccountsButton.vue'
import { vInlineHtml } from './inlineHtml/vInlineHtml'
import type { StreamLogDesktop } from './streamLogDesktop'

export const streamLogDesktop: StreamLogDesktop = {
  FileLinkMenu,
  BashLiveOutput,
  WorkerResultCards: WorkerResultCardsDesktop,
  MessageFullscreen,
  OpenAccountsButton,
  // The store is looked up per call: Pinia is installed after this module loads.
  runLogPath: (runId) => cachedLogPath(runId, useRunsStore().getRunLogPath),
  fileSrc: (path) => convertFileSrc(path),
  inlineHtml: vInlineHtml,
  openRunRef: openSentRunRef,
}
