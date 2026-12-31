<script setup lang="ts">
// Remote-control pairing dialog: the dialog chrome around RemotePairingPanel,
// which holds the whole pairing flow. Closing only dismisses the dialog — it
// does NOT end the remote session, so the phone stays connected; the user
// reopens it (sidebar Remote dot) to see status or stop it explicitly.
import { useI18n } from 'vue-i18n'
import { Modal, Button } from '@/components/ui'
import { Radio } from 'lucide-vue-next'
import RemotePairingPanel from './RemotePairingPanel.vue'

defineProps<{
  open: boolean
  runId: string | null
}>()

const emit = defineEmits<{ close: []; openSettings: [] }>()

const { t } = useI18n()
</script>

<template>
  <Modal :open="open" :title="t('remote.session.title')" size="sm" @close="emit('close')">
    <template #header>
      <Radio class="h-4 w-4 text-primary shrink-0" />
      <h3 class="text-sm font-semibold flex-1">{{ t('remote.session.heading') }}</h3>
    </template>

    <div class="p-6">
      <RemotePairingPanel
        :run-id="runId ?? undefined"
        @cancel="emit('close')"
        @open-settings="emit('openSettings')"
      />
    </div>

    <template #footer>
      <Button variant="ghost" @click="emit('close')">{{ t('common.close') }}</Button>
    </template>
  </Modal>
</template>
