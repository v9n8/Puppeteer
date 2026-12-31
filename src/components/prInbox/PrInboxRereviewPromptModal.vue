<script setup lang="ts">
// Edit the user's own re-review prompt (Display popover › Re-review prompt ›
// My prompt). An app setting shared by every window and carried by a settings
// backup; blank = the default prompt (pr_inbox::rereview::rereview_prompt).
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { invoke } from '@/lib/tauri'
import { REREVIEW_PROMPT_SETTING } from '@/lib/prInboxRereview'
import { Modal, Button, Textarea } from '@/components/ui'
import { logIgnored } from '@/lib/globalErrors'

const props = defineProps<{ open: boolean }>()
const emit = defineEmits<{ close: [] }>()

const { t } = useI18n()
const appSettings = useAppSettingsStore()
const { toastError } = useFeatureErrorToast()
const draft = ref('')
const saving = ref(false)

watch(() => props.open, async (isOpen) => {
  if (!isOpen) return
  // This window may not have read the settings yet.
  await appSettings.ensureLoaded().catch((err) => logIgnored('prInbox.rereviewSettings', err))
  draft.value = appSettings.settings?.[REREVIEW_PROMPT_SETTING] ?? ''
}, { immediate: true })

async function save() {
  const value = draft.value.trim()
  saving.value = true
  try {
    await invoke('update_setting', { key: REREVIEW_PROMPT_SETTING, value })
    if (appSettings.settings) appSettings.settings[REREVIEW_PROMPT_SETTING] = value
    void appSettings.notifyChanged([REREVIEW_PROMPT_SETTING])
    emit('close')
  } catch (e) {
    toastError(e, { summary: t('errors.settings.rereviewPromptSaveFailed') })
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Modal :open="open" :title="t('prInbox.rereviewPrompt.title')" size="sm" @close="emit('close')">
    <div class="flex flex-col gap-2 px-4 py-4">
      <Textarea v-model="draft" rows="6" :aria-label="t('prInbox.rereviewPrompt.title')" />
      <p class="text-xs text-muted-foreground">{{ t('prInbox.rereviewPrompt.hint') }}</p>
    </div>
    <template #footer>
      <Button variant="outline" @click="emit('close')">{{ t('common.cancel') }}</Button>
      <Button :disabled="saving" @click="save">{{ t('common.save') }}</Button>
    </template>
  </Modal>
</template>
