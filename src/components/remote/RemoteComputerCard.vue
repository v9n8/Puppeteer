<script setup lang="ts">
// "This computer" on Overview: allow remote control (off stops the relay connection),
// keep it awake, and which relay it uses with the connection state in words.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Monitor } from 'lucide-vue-next'
import { Card, ToggleSwitch } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { remoteTone } from '@/lib/remoteIndicator'
import { relayHost, remoteChip } from '@/lib/remoteScreen'
import RemoteKeepAwakeRow from './RemoteKeepAwakeRow.vue'

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const store = useRemoteControlStore()

const toggling = ref(false)
const enabled = computed(() => store.status?.enabled ?? false)
const host = computed(() => relayHost(store.status?.relay_url ?? ''))
const chip = computed(() => remoteChip(remoteTone(store.status), store.status?.reconnecting ?? false))

async function toggle() {
  if (toggling.value) return
  toggling.value = true
  const turnOn = !enabled.value
  try {
    if (turnOn) await store.enable()
    else await store.disable()
    toast.success(t(turnOn ? 'remote.page.toast.turnedOn' : 'remote.page.toast.turnedOff'))
  } catch (e) {
    toastError(e, { summary: t(turnOn ? 'remote.page.toast.turnOnFailed' : 'remote.page.toast.turnOffFailed') })
  } finally {
    toggling.value = false
  }
}
</script>

<template>
  <Card body-class="p-4 space-y-4">
    <template #header>
      <Monitor aria-hidden="true" class="h-4 w-4 text-primary" />
      <h2 class="text-sm font-semibold">{{ t('remote.overview.computer.title') }}</h2>
    </template>
    <!-- The sub-line stays visible (SettingsRow's hint is only a tooltip): it says what Off does. -->
    <div class="space-y-1">
      <SettingsRow :label="t('remote.overview.computer.allow')">
        <div class="flex min-[901px]:justify-end">
          <ToggleSwitch
            size="md"
            :checked="enabled"
            :disabled="!store.status"
            :loading="toggling"
            :label="t('remote.overview.computer.allow')"
            @toggle="toggle"
          />
        </div>
      </SettingsRow>
      <p class="text-2xs text-muted-foreground">{{ t('remote.overview.computer.allowHint') }}</p>
    </div>
    <RemoteKeepAwakeRow />
    <p class="text-2xs text-muted-foreground">
      <span class="font-mono">{{ t('remote.overview.computer.relay', { host }) }}</span> · {{ t(chip.key) }}
    </p>
  </Card>
</template>
