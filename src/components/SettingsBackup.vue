<script setup lang="ts">
// Settings → Backup & restore: export the whole Puppeteer configuration (settings, Skills/Rules
// library, MCP + VPS servers, account metadata, notes, projects) into one file and import it
// on another machine. Secrets only travel when the user sets a password (sealed backend-side with
// Argon2id + XChaCha20-Poly1305). Import merges by name and never deletes local items.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { open, save } from '@tauri-apps/plugin-dialog'
import { ArchiveRestore, Download, FileUp, KeyRound, Upload } from 'lucide-vue-next'
import { Button, Card, Checkbox, FormField, InfoTip, Input, SectionLabel, Spinner, ToggleSwitch } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import BackupContents from '@/components/BackupContents.vue'
import BackupImportReport from '@/components/BackupImportReport.vue'
import BackupImportItems from '@/components/settings/BackupImportItems.vue'
import AutoBackupSettings from '@/components/settings/AutoBackupSettings.vue'
import AwsProfileImport from '@/components/settings/AwsProfileImport.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { invoke } from '@/lib/tauri'
import { passwordError } from '@/lib/autoBackup'
import {
  defaultTicks,
  featureLabelKey,
  featureRiskKey,
  formatExportedAt,
  skipList,
  tickedFeatureIds,
  type BackupInfo,
  type ImportReport,
} from '@/lib/settingsBackup'

const MIN_PASSWORD = 8
const FILE_EXT = 'puppeteer-backup'

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

// The automatic backup block shows the last export / import time.
const autoBackup = ref<InstanceType<typeof AutoBackupSettings> | null>(null)

// ---- Export ----
const includeSecrets = ref(false)
const exportPassword = ref('')
const exportPasswordConfirm = ref('')
const exporting = ref(false)

// Counts characters like the backend's `chars()`, so an emoji password is not refused there after passing here.
const exportProblem = computed(() => includeSecrets.value ? passwordError(exportPassword.value, exportPasswordConfirm.value, MIN_PASSWORD) : '')
const exportError = computed(() => {
  if (exportProblem.value === 'tooShort') return t('settings.backup.export.passwordTooShort', { n: MIN_PASSWORD })
  if (exportProblem.value === 'mismatch') return t('settings.backup.export.passwordMismatch')
  return ''
})
// Shown once a password is typed, under the field it is about: too short under the password, a mismatch under the confirmation.
const exportErrorField = computed(() => {
  if (!exportError.value || !exportPassword.value) return null
  return exportProblem.value === 'tooShort' ? 'password' : 'confirm'
})

async function runExport() {
  if (exporting.value || exportError.value) return
  const stamp = new Date().toISOString().slice(0, 10)
  const path = await save({
    defaultPath: `puppeteer-settings-${stamp}.${FILE_EXT}`,
    filters: [{ name: 'Puppeteer backup', extensions: [FILE_EXT] }],
  })
  if (!path) return
  exporting.value = true
  try {
    await invoke<BackupInfo>('export_settings_backup', {
      path,
      password: includeSecrets.value ? exportPassword.value : null,
    })
    exportPassword.value = ''
    exportPasswordConfirm.value = ''
    toast.success(t('settings.backup.export.done'))
    void autoBackup.value?.refresh()
  } catch (e) {
    toastError(e, { summary: t('settings.backup.exportFailed') })
  } finally {
    exporting.value = false
  }
}

// ---- Import ----
const importPath = ref<string | null>(null)
const importInfo = ref<BackupInfo | null>(null)
const importPassword = ref('')
const createMissingDirs = ref(true)
const importing = ref(false)
const report = ref<ImportReport | null>(null)
// Opt-in features the backup would turn on: unticked for every new file, so nothing risky turns on unasked.
const enabledFeatures = ref<Record<string, boolean>>({})
// The backup's entries the import writes: every new / overwriting one until the user unticks it.
const itemTicks = ref<Record<string, boolean>>({})

async function chooseFile() {
  const selected = await open({
    multiple: false,
    filters: [{ name: 'Puppeteer backup', extensions: [FILE_EXT, 'json'] }],
  })
  if (!selected || Array.isArray(selected)) return
  report.value = null
  importPassword.value = ''
  enabledFeatures.value = {}
  try {
    importInfo.value = await invoke<BackupInfo>('inspect_settings_backup', { path: selected })
    importPath.value = selected
    itemTicks.value = defaultTicks(importInfo.value.items ?? [])
  } catch (e) {
    importInfo.value = null
    importPath.value = null
    toastError(e, { summary: t('settings.backup.readFailed') })
  }
}

async function runImport() {
  if (!importPath.value || importing.value) return
  importing.value = true
  try {
    report.value = await invoke<ImportReport>('import_settings_backup', {
      path: importPath.value,
      password: importInfo.value?.hasSecrets && importPassword.value ? importPassword.value : null,
      createMissingDirs: createMissingDirs.value,
      enableFeatures: tickedFeatureIds(importInfo.value?.optInFeatures ?? [], enabledFeatures.value),
      skipItems: skipList(importInfo.value?.items ?? [], itemTicks.value),
    })
    importPassword.value = ''
    importInfo.value = null
    importPath.value = null
    toast.success(t('settings.backup.import.done'))
    void autoBackup.value?.refresh()
  } catch (e) {
    toastError(e, { summary: t('settings.backup.importFailed') })
  } finally {
    importing.value = false
  }
}

function cancelImport() {
  importInfo.value = null
  importPath.value = null
  importPassword.value = ''
}
</script>

<template>
  <Card body-class="p-4 space-y-5" data-settings-id="devices-backup">
    <template #header>
      <ArchiveRestore class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('settings.backup.title') }}</span>
      <InfoTip :text="t('settings.backup.help')" />
    </template>

    <!-- Export -->
    <section class="space-y-3">
      <SectionLabel>{{ t('settings.backup.export.title') }}</SectionLabel>

      <SettingsRow :label="t('settings.backup.export.includeSecrets')" :hint="t('settings.backup.export.includeSecretsHint')">
        <div class="flex min-[901px]:justify-end">
          <ToggleSwitch
            size="md"
            :checked="includeSecrets"
            :label="t('settings.backup.export.includeSecrets')"
            @toggle="includeSecrets = !includeSecrets"
          />
        </div>
      </SettingsRow>

      <div v-if="includeSecrets" class="space-y-3">
        <FormField :label="t('settings.backup.export.password')" :error="exportErrorField === 'password' ? exportError : null">
          <Input v-model="exportPassword" type="password" autocomplete="new-password" />
        </FormField>
        <FormField :label="t('settings.backup.export.passwordConfirm')" :error="exportErrorField === 'confirm' ? exportError : null">
          <Input v-model="exportPasswordConfirm" type="password" autocomplete="new-password" />
        </FormField>
        <p class="flex items-start gap-1.5 text-2xs text-warning">
          <KeyRound class="mt-px h-3 w-3 shrink-0" />
          {{ t('settings.backup.export.passwordWarning') }}
        </p>
      </div>
      <p v-else class="text-2xs text-muted-foreground">{{ t('settings.backup.export.noSecretsHint') }}</p>

      <Button size="sm" :disabled="exporting || !!exportError" @click="runExport">
        <Spinner v-if="exporting" size="sm" />
        <Download v-else class="h-3.5 w-3.5" />
        {{ t('settings.backup.export.button') }}
      </Button>
    </section>

    <div class="border-t border-border/60" />

    <!-- Import -->
    <section class="space-y-3">
      <SectionLabel>
        {{ t('settings.backup.import.title') }}
        <template #actions><InfoTip :text="t('settings.backup.import.help')" /></template>
      </SectionLabel>

      <Button v-if="!importInfo" variant="outline" size="sm" @click="chooseFile">
        <FileUp class="h-3.5 w-3.5" />
        {{ t('settings.backup.import.choose') }}
      </Button>

      <div v-else class="space-y-3 rounded-lg border border-border/60 bg-muted/20 p-3">
        <div class="text-2xs text-muted-foreground space-y-0.5">
          <div class="truncate font-mono" :title="importPath ?? ''">{{ importPath }}</div>
          <div>
            {{ t('settings.backup.import.exportedAt', { at: formatExportedAt(importInfo.exportedAt), version: importInfo.appVersion || '?' }) }}
          </div>
        </div>
        <BackupContents :info="importInfo" />
        <BackupImportItems v-if="importInfo.items?.length" v-model="itemTicks" :items="importInfo.items" />
        <p v-else-if="importInfo.itemsError" class="text-2xs text-muted-foreground">
          {{ t('backupImport.items.unavailable', { error: importInfo.itemsError }) }}
        </p>
        <AwsProfileImport v-if="importPath" :path="importPath" />

        <SettingsRow v-if="importInfo.hasSecrets" :label="t('settings.backup.import.password')" :hint="t('settings.backup.import.passwordHint')">
          <Input
            v-model="importPassword"
            type="password"
            autocomplete="off"
            :placeholder="t('settings.backup.import.password')"
          />
        </SettingsRow>
        <p v-else class="text-2xs text-muted-foreground">{{ t('settings.backup.import.noSecrets') }}</p>

        <div v-if="importInfo.counts.projects" class="flex items-center gap-1.5">
          <label class="flex items-center gap-2 text-xs">
            <!-- The box carries the name and tooltip; the text is hidden from screen readers so it is read once. -->
            <Checkbox v-model="createMissingDirs" :label="t('settings.backup.import.createMissingDirs')" />
            <span aria-hidden="true">{{ t('settings.backup.import.createMissingDirs') }}</span>
          </label>
          <InfoTip :text="t('settings.backup.import.createMissingDirsHint')" />
        </div>

        <div v-if="importInfo.optInFeatures?.length" class="space-y-1.5">
          <p class="text-xs font-medium">{{ t('features.importConsent.title') }}</p>
          <p class="text-2xs text-muted-foreground">{{ t('features.importConsent.hint') }}</p>
          <label v-for="id in importInfo.optInFeatures" :key="id" class="flex items-start gap-2 text-xs">
            <Checkbox
              :model-value="enabledFeatures[id] === true"
              class="mt-0.5"
              :label="t(featureLabelKey(id))"
              :aria-describedby="`backup-feature-risk-${id}`"
              @update:model-value="enabledFeatures[id] = $event"
            />
            <span>
              <span aria-hidden="true">{{ t(featureLabelKey(id)) }}</span>
              <span :id="`backup-feature-risk-${id}`" class="block text-2xs text-warning">{{ t(featureRiskKey(id)) }}</span>
            </span>
          </label>
        </div>

        <div class="flex items-center gap-2">
          <Button size="sm" :disabled="importing" @click="runImport">
            <Spinner v-if="importing" size="sm" />
            <Upload v-else class="h-3.5 w-3.5" />
            {{ t('settings.backup.import.button') }}
          </Button>
          <Button variant="ghost" size="sm" :disabled="importing" @click="cancelImport">
            {{ t('settings.backup.import.cancel') }}
          </Button>
        </div>
      </div>

      <!-- Result -->
      <BackupImportReport v-if="report" :report="report" />
    </section>

    <div class="border-t border-border/60" />

    <AutoBackupSettings ref="autoBackup" />
  </Card>
</template>
