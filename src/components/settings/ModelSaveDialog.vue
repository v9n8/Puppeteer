<script setup lang="ts">
// Settings › Model › "Save model changes?" (V3-63): what turns on and off, when the
// save moves nothing. A save that moves defaults, routing rows or sessions is
// confirmed in the impact dialog instead (ModelSettings, useImpactConfirm).
import { useI18n } from 'vue-i18n'
import { Button, Modal } from '@/components/ui'

defineProps<{
  open: boolean
  summary: { on: string[]; off: string[] }
  busy: boolean
}>()

const emit = defineEmits<{
  cancel: []
  confirm: []
}>()

const { t } = useI18n()
</script>

<template>
  <Modal
    :open="open"
    :title="t('settings.model.save.title')"
    size="md"
    :closable="!busy"
    :dismiss-on-overlay="false"
    @close="emit('cancel')"
  >
    <div class="space-y-3 p-4" role="alertdialog" :aria-label="t('settings.model.save.title')">
      <p class="text-sm text-muted-foreground">
        <template v-if="summary.on.length">{{ t('settings.model.save.turnOn', { ids: summary.on.join(', ') }) }}</template>
        <template v-if="summary.on.length && summary.off.length"> · </template>
        <template v-if="summary.off.length">{{ t('settings.model.save.turnOff', { ids: summary.off.join(', ') }) }}</template>
      </p>
    </div>
    <template #footer>
      <Button variant="outline" :disabled="busy" @click="emit('cancel')">{{ t('settings.model.cancel') }}</Button>
      <Button :disabled="busy" @click="emit('confirm')">
        {{ busy ? t('settings.model.save.saving') : t('settings.model.save.confirm') }}
      </Button>
    </template>
  </Modal>
</template>
