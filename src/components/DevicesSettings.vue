<script setup lang="ts">
// Settings → Remote control: the temporary home of Remote until it gets its own screen.
// The relay card (relay, device name, master password), then the Remote Control card.
// Backup has its own section now.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner } from '@/components/ui'
import DeviceRelaySettings from '@/components/remote/DeviceRelaySettings.vue'
import RemoteControlSettings from '@/components/remote/RemoteControlSettings.vue'
import { REMOTE_FEATURE } from '@/lib/remoteIndicator'
import { useFeaturesStore } from '@/stores/features'

const { t } = useI18n()
const features = useFeaturesStore()
// Fails closed: off until the tree loads, and if it fails to load, so the Remote panel (or its
// notice) never flashes in, starts polling or offers a switch the backend refuses. The section is
// already hidden from the nav then, but a link may open it before the tree arrives.
const remoteOn = computed(() => features.isOn(REMOTE_FEATURE))
</script>

<template>
  <div v-if="remoteOn" class="space-y-4">
    <!-- The relay is not deployed nor fully tested yet, so the notice warns before the Remote cards. -->
    <Banner tone="warning">{{ t('settings.devicesBeta.notice') }}</Banner>
    <DeviceRelaySettings />
    <RemoteControlSettings />
  </div>
</template>
