<script setup lang="ts">
// Settings → System › "Storage": the age after which old files are cleaned
// automatically (`storage_cleanup_days`, `storage_cleanup`), the last
// cleanup, and the age after which finished sessions are archived
// (`archive_auto_days`, `storage_cleanup::archive_auto`). Per machine: Remote Control cannot change it and a backup leaves it
// out. What is on disk, and "Clean now", live on the Stats page.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, onMounted, ref, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { emit as emitEvent } from '@tauri-apps/api/event'
import { HardDrive } from 'lucide-vue-next'
import { Card, Input } from '@/components/ui'
import { SCREEN_OPEN_ROUTE, type ScreenOpenRoute } from '@/lib/detachedScreens'
import { IS_SETTINGS_WINDOW } from '@/lib/windowMode'
import { errorText } from '@/lib/featureGate'
import { formatSize } from '@/lib/formatSize'
import { formatLast, isValidDays, type LastCleanup } from '@/lib/storageCleanup'
import { previewStorageCleanup } from '@/stores/stats'
import { useFeaturesStore } from '@/stores/features'
import { useSettingsForm } from './useSettingsForm'
import SettingsRow from './SettingsRow.vue'

const { t } = useI18n()
const { settings } = useSettingsForm()
const features = useFeaturesStore()

const value = computed(() => String(settings.value.storage_cleanup_days ?? '').trim())
// The backend takes anything else as the default; say so instead of failing quietly.
const invalid = computed(() => value.value !== '' && !isValidDays(value.value))
const off = computed(() => value.value === '0' || !features.isOn('app.storage_cleanup'))
// The backend reads anything but 0 or 7–3650 as off.
const archiveValue = computed(() => String(settings.value.archive_auto_days ?? '').trim())
const archiveInvalid = computed(() => archiveValue.value !== '' && !isValidDays(archiveValue.value))
// An invalid value is an error of its field (red, announced, the input marked invalid), not a grey hint.
const daysErrorId = useId()
const archiveErrorId = useId()

const last = ref<LastCleanup | null>(null)
const lastLoaded = ref(false)
// "No cleanup yet" would be false when the preview itself failed.
const lastError = ref('')
const lastText = computed(() => {
  const l = formatLast(last.value)
  if (!l) return t('storageCleanup.settings.never')
  const text = t('storageCleanup.settings.lastSummary', {
    when: formatDateTime(l.at),
    trigger: t(`storageCleanup.settings.trigger.${l.trigger}`),
    files: l.files.toLocaleString(),
    size: formatSize(l.bytes),
  }, l.files)
  return l.errors ? `${text} · ${t('storageCleanup.settings.lastErrors', { n: l.errors })}` : text
})

// Stats opens on its Storage tab, what this card is about.
const STATS_STORAGE = '/stats?tab=storage'

// The Settings window has no router view: ask the main window to open the page.
function openStats() {
  void emitEvent(SCREEN_OPEN_ROUTE, { path: STATS_STORAGE } satisfies ScreenOpenRoute)
}

onMounted(async () => {
  try {
    last.value = (await previewStorageCleanup()).last
  } catch (e) {
    console.warn('[storage-settings] preview failed', e)
    lastError.value = t('storageCleanup.previewFailed', { error: errorText(e, t) })
  } finally {
    lastLoaded.value = true
  }
})
</script>

<template>
  <Card body-class="p-4 space-y-4">
    <template #header>
      <HardDrive class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('storageCleanup.settings.title') }}</span>
    </template>

    <SettingsRow search-id="storage-days" :label="t('storageCleanup.settings.days')" :hint="t('storageCleanup.settings.daysHint')">
      <Input
        v-model="settings.storage_cleanup_days"
        type="number"
        min="0"
        max="3650"
        placeholder="30"
        :aria-invalid="invalid || undefined"
        :aria-describedby="invalid ? daysErrorId : undefined"
      />
    </SettingsRow>
    <p v-if="invalid" :id="daysErrorId" role="alert" class="text-2xs leading-relaxed text-destructive">{{ t('storageCleanup.settings.invalid') }}</p>
    <p v-else class="text-2xs leading-relaxed text-muted-foreground">
      {{ off ? t('storageCleanup.settings.off') : t('storageCleanup.settings.range') }}
    </p>

    <div class="space-y-1 text-xs" data-settings-id="storage-last">
      <p class="text-muted-foreground">{{ t('storageCleanup.settings.last') }}</p>
      <p v-if="lastLoaded" :class="lastError && 'text-warning'">{{ lastError || lastText }}</p>
      <button v-if="IS_SETTINGS_WINDOW" type="button" class="text-2xs text-primary hover:underline cursor-pointer" @click="openStats">{{ t('storageCleanup.settings.openStats') }}</button>
      <RouterLink v-else :to="STATS_STORAGE" class="text-2xs text-primary hover:underline">{{ t('storageCleanup.settings.openStats') }}</RouterLink>
    </div>

    <SettingsRow search-id="storage-archiveDays" :label="t('storageCleanup.settings.archiveDays')" :hint="t('storageCleanup.settings.archiveDaysHint')">
      <Input
        v-model="settings.archive_auto_days"
        type="number"
        min="0"
        max="3650"
        placeholder="0"
        :aria-invalid="archiveInvalid || undefined"
        :aria-describedby="archiveInvalid ? archiveErrorId : undefined"
      />
    </SettingsRow>
    <p v-if="archiveInvalid" :id="archiveErrorId" role="alert" class="text-2xs leading-relaxed text-destructive">{{ t('storageCleanup.settings.archiveInvalid') }}</p>
    <p v-else class="text-2xs leading-relaxed text-muted-foreground">{{ t('storageCleanup.settings.archiveRange') }}</p>
  </Card>
</template>
