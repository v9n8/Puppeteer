<script setup lang="ts">
// Overview tab. Not paired yet: the pairing panel on the page. Paired: the phone, the
// latest activity and this computer. Switched off: a banner with the one way back on
// (the panel cannot make a link while the agent is off).
import { ref, watchEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { Banner, Button } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRemoteControlStore } from '@/stores/remoteControl'
import RemotePairingPanel from './RemotePairingPanel.vue'
import RemotePhoneCard from './RemotePhoneCard.vue'
import RemoteComputerCard from './RemoteComputerCard.vue'
import RemoteActivityLog from './RemoteActivityLog.vue'

const props = defineProps<{ screen: 'pair' | 'active'; paused: boolean; shown: boolean }>()
const emit = defineEmits<{ openSettings: [] }>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const store = useRemoteControlStore()

const PAIR_STEPS = ['remote.overview.pair.step1', 'remote.overview.pair.step2', 'remote.overview.pair.step3']
const turningOn = ref(false)

// The pairing panel makes a link when it mounts, so it opens only in sight: this tab stays
// mounted behind Activity / Settings, where Revoke all or an idle expiry can turn it to 'pair'.
// Once open it survives tab switches; it closes when pairing is no longer the screen.
const pairOpen = ref(false)
watchEffect(() => {
  if (props.screen !== 'pair' || props.paused) pairOpen.value = false
  else if (props.shown) pairOpen.value = true
})

async function turnOn() {
  if (turningOn.value) return
  turningOn.value = true
  try {
    await store.enable()
    toast.success(t('remote.page.toast.turnedOn'))
  } catch (e) {
    toastError(e, { summary: t('remote.page.toast.turnOnFailed') })
  } finally {
    turningOn.value = false
  }
}
</script>

<template>
  <div class="space-y-5">
    <Banner v-if="paused" tone="warning">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span>{{ t('remote.page.paused.text') }}</span>
        <Button size="sm" :disabled="turningOn" @click="turnOn">{{ t('remote.page.paused.turnOn') }}</Button>
      </div>
    </Banner>

    <section v-if="pairOpen" class="space-y-4">
      <h2 class="text-base font-semibold text-foreground">{{ t('remote.overview.pair.title') }}</h2>
      <ol class="list-decimal space-y-1 pl-5 text-sm text-foreground" :aria-label="t('remote.overview.pair.stepsLabel')">
        <li v-for="key in PAIR_STEPS" :key="key">{{ t(key) }}</li>
      </ol>
      <!-- No run: the backend lands the phone on the latest one. -->
      <RemotePairingPanel @paired="toast.success(t('remote.page.toast.phonePaired'))" @open-settings="emit('openSettings')" />
    </section>

    <template v-else-if="screen === 'active'">
      <RemotePhoneCard :paused="paused" />
      <div class="space-y-1.5">
        <RemoteActivityLog :limit="3" />
        <div class="flex justify-end">
          <RouterLink :to="{ query: { tab: 'activity' } }" replace class="text-xs text-primary hover:underline">
            {{ t('remote.overview.recent.seeAll') }}
          </RouterLink>
        </div>
      </div>
      <RemoteComputerCard />
    </template>
  </div>
</template>
