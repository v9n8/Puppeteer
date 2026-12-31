<script setup lang="ts">
// Host-side Remote Control settings. Lets the Owner enable the feature; the
// activity log is RemoteActivityLog, and the relay, device name and master
// password it uses are in DeviceRelaySettings. A device is paired from the
// sidebar Remote dot (RemoteIndicator → RemoteSessionModal).
import { onMounted, onUnmounted, ref, computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Card, Badge, InfoTip, ToggleSwitch, Spinner } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRemoteControlStore } from '@/stores/remoteControl'
import RemotePushSettings from './RemotePushSettings.vue'
import RemoteActivityLog from './RemoteActivityLog.vue'
import { Radio, Wifi, WifiOff } from 'lucide-vue-next'

const store = useRemoteControlStore()
const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

const togglingEnabled = ref(false)
const savingKeepAwake = ref(false)

let stopWatch: (() => void) | null = null

const status = computed(() => store.status)
const enabled = computed(() => status.value?.enabled ?? false)
const running = computed(() => status.value?.running ?? false)
const connected = computed(() => status.value?.connected ?? false)
const reconnecting = computed(() => status.value?.reconnecting ?? false)
const keepAwake = computed(() => status.value?.keep_awake ?? false)
// Can't start the agent without a relay to dial — allow turning OFF anytime, but
// only allow turning ON once a Relay URL has been saved.
const canToggle = computed(() => enabled.value || !!status.value?.relay_url?.trim())
// How a remote session is opened, in the (i) beside the switch. A tooltip is
// plain text, so the two names lose the bold the inline hint gave them.
const perRunHint = computed(() => t('remote.settings.perRunHint', {
  remote: t('remote.settings.remote'),
  masterPassword: t('remote.settings.masterPasswordInline'),
}))

async function load() {
  try {
    await store.refreshStatus()
  } catch (e) {
    toastError(e, { summary: t('errors.remote.loadFailed') })
  }
}

onMounted(() => {
  load()
  // Remote sessions come and go from another device: the shared status feed
  // (remote:// events + a slow poll) keeps the badge and switch current.
  stopWatch = store.watchStatus()
})

onUnmounted(() => {
  stopWatch?.()
})

async function toggleEnabled() {
  togglingEnabled.value = true
  try {
    if (enabled.value) {
      await store.disable()
      toast.success(t('remote.settings.toast.disabled'))
    } else {
      await store.enable()
      toast.success(t('remote.settings.toast.enabled'))
    }
  } catch (e) {
    toastError(e)
  } finally {
    togglingEnabled.value = false
  }
}

async function toggleKeepAwake() {
  if (savingKeepAwake.value) return
  savingKeepAwake.value = true
  try {
    await store.setKeepAwake(!keepAwake.value)
  } catch (e) {
    toastError(e, { summary: t('errors.remote.saveFailed') })
  } finally {
    savingKeepAwake.value = false
  }
}
</script>

<template>
  <div class="space-y-6">
    <!-- Status + enable toggle -->
    <Card>
      <template #header>
        <Radio class="h-4 w-4 text-primary" />
        <div class="flex flex-1 items-center gap-2">
          <h3 class="text-sm font-semibold">{{ t('remote.settings.title') }}</h3>
          <InfoTip :text="t('remote.settings.intro')" />
        </div>
        <Badge v-if="enabled && connected" tone="success" class="gap-1">
          <Wifi class="h-3 w-3" /> {{ t('remote.settings.connected') }}
        </Badge>
        <Badge v-else-if="enabled && reconnecting" tone="warning" class="gap-1">
          <Spinner size="xs" /> {{ t('remote.settings.reconnecting') }}
        </Badge>
        <Badge v-else-if="enabled && running" tone="warning" class="gap-1">
          <WifiOff class="h-3 w-3" /> {{ t('remote.settings.waiting') }}
        </Badge>
        <Badge v-else tone="neutral">{{ t('remote.settings.off') }}</Badge>
      </template>
      <div class="p-4 space-y-4">
        <!-- Master on/off switch. This is the primary control for the feature,
             so it reads as a switch rather than competing with "Save settings". -->
        <div
          class="flex items-center justify-between gap-4 rounded-lg border border-border/60 bg-muted/20 px-3.5 py-3"
        >
          <div class="min-w-0">
            <div class="flex items-center gap-1.5">
              <p class="text-sm font-medium text-foreground">{{ t('remote.settings.enable') }}</p>
              <InfoTip :text="perRunHint" />
            </div>
            <p class="mt-0.5 text-2xs text-muted-foreground">
              <template v-if="enabled && connected">{{ t('remote.settings.state.connected') }}</template>
              <template v-else-if="enabled">{{ t('remote.settings.state.running') }}</template>
              <template v-else-if="!canToggle">{{ t('remote.settings.state.needsRelay') }}</template>
              <template v-else>{{ t('remote.settings.state.off') }}</template>
            </p>
          </div>
          <ToggleSwitch
            size="md"
            :checked="enabled"
            :label="t('remote.settings.enable')"
            :disabled="!canToggle"
            :loading="togglingEnabled"
            @toggle="toggleEnabled"
          />
        </div>

        <!-- Idle sleep drops the relay socket, so the phone loses the Host. -->
        <SettingsRow search-id="devices-remoteKeepAwake" :label="t('remote.settings.keepAwake')" :hint="t('remote.settings.keepAwakeHint')">
          <div class="flex min-[901px]:justify-end">
            <ToggleSwitch
              size="md"
              :checked="keepAwake"
              :disabled="!status || savingKeepAwake"
              :loading="savingKeepAwake"
              :label="t('remote.settings.keepAwake')"
              @toggle="toggleKeepAwake"
            />
          </div>
        </SettingsRow>
      </div>
    </Card>

    <!-- Web Push to paired phones -->
    <RemotePushSettings />

    <RemoteActivityLog />
  </div>
</template>
