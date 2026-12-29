<script setup lang="ts">
// Settings → Devices: the relay card (relay, device name, master password), then a tab
// each for Remote Control and for the offline backup. While Remote is locked off for this
// release only the notice and the backup show: the relay card and the Remote tab serve
// Remote alone, and a tab strip with one live tab would be a control that does nothing.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner } from '@/components/ui'
import DeviceRelaySettings from '@/components/remote/DeviceRelaySettings.vue'
import RemoteControlSettings from '@/components/remote/RemoteControlSettings.vue'
import SettingsBackup from '@/components/SettingsBackup.vue'
import { isModuleAvailable } from '@/lib/featureGate'
import { useFeaturesStore } from '@/stores/features'

export type DevicesTab = 'remote' | 'backup'

const tab = defineModel<DevicesTab>('tab', { default: 'remote' })
const TABS: DevicesTab[] = ['remote', 'backup']
const { t } = useI18n()
const features = useFeaturesStore()
// Fails closed: off until the tree loads, and if it fails to load, so the Remote panel never
// flashes in, starts polling or offers a switch the backend refuses.
const remoteOff = computed(() => !isModuleAvailable(features.tree, 'remote'))
</script>

<template>
  <div class="space-y-4">
    <!-- The relay is not deployed nor fully tested yet, so Remote Control is off. The notice names
         the relay and Remote Control only: the backup writes a local file and does not need the relay. -->
    <Banner tone="warning">{{ t('settings.devicesBeta.notice') }}</Banner>

    <DeviceRelaySettings v-if="!remoteOff" />

    <div v-if="!remoteOff" class="flex border-b border-border/60 text-xs font-medium" role="tablist">
      <button
        v-for="id in TABS"
        :key="id"
        type="button"
        role="tab"
        :aria-selected="tab === id"
        class="px-3 py-2 transition-colors cursor-pointer"
        :class="tab === id ? 'text-foreground border-b-2 border-primary' : 'text-muted-foreground hover:text-foreground'"
        @click="tab = id"
      >
        {{ t(`settings.devicesTabs.${id}`) }}
      </button>
    </div>

    <RemoteControlSettings v-if="!remoteOff && tab === 'remote'" />
    <SettingsBackup v-else />
  </div>
</template>
