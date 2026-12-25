<script setup lang="ts">
// "Hooks off" chip of the session info bar: the Claude sidecar turns the user's
// own hooks off (they could call an MCP tool past the guard) and logs a notice
// at each CLI start. The log shows that notice once; this chip keeps saying it,
// for the viewed session once its log showed the notice (lib/hooksOffNotice).
// With the user's command hooks on, the partial notice gives its own label.
// A Codex session never logs it, so never shows the chip.
// Its popup says what is off, why, what still runs and the setting's state
// (lib/hooksOffPanel), and opens Settings on the switch row.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { Settings, WebhookOff } from 'lucide-vue-next'
import { DropdownMenu, DropdownItem } from '@/components/ui'
import { hooksOffKind, hooksOffSeenRun, type HooksNoticeKind } from '@/lib/hooksOffNotice'
import {
  hooksOffPanelKeys, hooksOffSettingsPlace, hooksOffStateKey, hooksOffStatePending, userHooksBlocked,
} from '@/lib/hooksOffPanel'
import { settingsLocation } from '@/lib/settingsSections'
import { useAppSettingsStore } from '@/stores/appSettings'
import { INFO_CHIP } from './infoBarStyle'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const router = useRouter()
const appSettings = useAppSettingsStore()
const { currentRunId, historyEntries, liveEntries, isViewingHistory } = useRunSession()

const paneEntries = () => (isViewingHistory.value ? historyEntries.value : liveEntries.value)
// The scan reruns as entries stream in; the watch below fires only when the run
// changes or the notice comes or goes.
const paneKind = computed(() => hooksOffKind(paneEntries()))
const seenRun = ref<string | null>(null)
// Kept like `seenRun` while the notice is paged out.
const seenKind = ref<HooksNoticeKind>('full')
watch(
  [currentRunId, paneKind],
  ([id, kind]) => {
    seenRun.value = hooksOffSeenRun(seenRun.value, id, paneEntries())
    if (kind) seenKind.value = kind
  },
  { immediate: true },
)
const shown = computed(() => !!seenRun.value && seenRun.value === currentRunId.value)
const partial = computed(() => seenKind.value === 'partial')
// The saved setting, not the notice: a change applies from the session's next turn.
const blocked = computed(() => userHooksBlocked(appSettings.settings?.claude_block_user_hooks))
const stateKey = computed(() => hooksOffStateKey(blocked.value))
const statePending = computed(() => hooksOffStatePending(seenKind.value, blocked.value))

// The router guard opens Settings here or in its own window, per the user's choice.
function openSettings() {
  router.push(settingsLocation(hooksOffSettingsPlace())).catch((e) => console.error('[hooksOff] cannot open Settings', e))
}
</script>

<template>
  <DropdownMenu v-if="shown" align="right" prefer="above">
    <template #trigger="{ open }">
      <button
        type="button"
        :class="INFO_CHIP"
        aria-haspopup="menu"
        :aria-expanded="open"
      >
        <WebhookOff class="h-3.5 w-3.5 shrink-0" />
        {{ t(partial ? 'run.infoBar.hooksOff.partialLabel' : 'run.infoBar.hooksOff.label') }}
      </button>
    </template>
    <div class="w-[19rem]">
      <div class="flex flex-col gap-2 p-3" @click.stop>
        <p class="m-0 text-sm font-semibold">{{ t(partial ? 'run.infoBar.hooksOff.partialHeading' : 'run.infoBar.hooksOff.heading') }}</p>
        <p v-for="key in hooksOffPanelKeys(seenKind)" :key="key" class="m-0 text-2xs text-muted-foreground">{{ t(key) }}</p>
        <p class="m-0 text-2xs">{{ t(stateKey) }}</p>
        <p v-if="statePending" class="m-0 text-2xs text-muted-foreground">{{ t('run.infoBar.hooksOff.statePending') }}</p>
      </div>
      <div class="border-t border-border pt-1">
        <DropdownItem variant="primary" @click="openSettings">
          <Settings class="h-3.5 w-3.5 shrink-0" />
          <span class="min-w-0 flex-1">{{ t('run.infoBar.hooksOff.openSettings') }}</span>
        </DropdownItem>
      </div>
    </div>
  </DropdownMenu>
</template>
