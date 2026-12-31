<script setup lang="ts">
// "Keep this computer awake" while Remote control runs: idle sleep drops the relay
// connection, so the phone loses the computer. Shown on Overview and in Settings › Computer.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { ToggleSwitch } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useRemoteControlStore } from '@/stores/remoteControl'

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const store = useRemoteControlStore()

const saving = ref(false)
const keepAwake = computed(() => store.status?.keep_awake ?? false)

async function toggle() {
  if (saving.value) return
  saving.value = true
  try {
    await store.setKeepAwake(!keepAwake.value)
  } catch (e) {
    toastError(e, { summary: t('errors.remote.saveFailed') })
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <SettingsRow :label="t('remote.settingsTab.computer.keepAwake')" :hint="t('remote.settingsTab.computer.keepAwakeHint')">
    <div class="flex min-[901px]:justify-end">
      <ToggleSwitch
        size="md"
        :checked="keepAwake"
        :disabled="!store.status || saving"
        :loading="saving"
        :label="t('remote.settingsTab.computer.keepAwake')"
        @toggle="toggle"
      />
    </div>
  </SettingsRow>
</template>
