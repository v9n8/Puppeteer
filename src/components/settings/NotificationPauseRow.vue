<script setup lang="ts">
// Settings › Notifications: "Pause notifications", the same choices and state as
// the tray (and the only way in where the desktop shows no tray, e.g. some Linux
// desktops). Goes through its own command, not useSettingsForm: the backend works
// out the deadline and drops the banners.
import { onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { PAUSE_PRESETS, PAUSE_PRESET_LABELS, pauseClock, type PausePreset } from '@/lib/notificationPause'
import { useNotificationPauseStore } from '@/stores/notificationPause'
import SettingsRow from './SettingsRow.vue'

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const store = useNotificationPauseStore()

onMounted(() => store.start())

async function choose(preset: PausePreset) {
  try {
    await store.pause(preset)
  } catch (e) {
    toastError(e, { summary: t('tray.pause.failed') })
  }
}
</script>

<template>
  <SettingsRow :label="t('tray.pause.title')" :description="t('tray.pause.hint')">
    <div class="flex flex-wrap items-center gap-2 min-[901px]:justify-end">
      <template v-if="store.until">
        <span class="text-xs text-muted-foreground">{{ t('tray.pause.pausedUntil', { time: pauseClock(store.until) }) }}</span>
        <Button size="xs" variant="outline" @click="choose('off')">{{ t('tray.pause.resume') }}</Button>
      </template>
      <template v-else>
        <Button v-for="p in PAUSE_PRESETS" :key="p" size="xs" variant="outline" @click="choose(p)">
          {{ t(PAUSE_PRESET_LABELS[p]) }}
        </Button>
      </template>
    </div>
  </SettingsRow>
</template>
