<script setup lang="ts">
// The file viewer's reload button. Turns red with a "Changed" tag when the open
// file no longer matches the disk (useDiskChange), and asks before a reload
// would throw away unsaved edits — in both states.
import { useI18n } from 'vue-i18n'
import { RefreshCw } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { reloadAfterConfirm } from '@/lib/diskChange'

const props = defineProps<{ changed: boolean; dirty: boolean; reloading: boolean }>()
const emit = defineEmits<{ reload: [] }>()

const { t } = useI18n()
const { confirm } = useConfirm()

function onClick() {
  void reloadAfterConfirm(
    props.dirty,
    () => confirm({ message: t('files.viewer.discardEditsTitle'), confirmLabel: t('files.viewer.reloadAndDiscard') }),
    () => emit('reload'),
  )
}
</script>

<template>
  <Button
    v-if="changed"
    variant="ghost"
    size="xs"
    class="shrink-0 border border-destructive/50 bg-destructive/10 text-destructive hover:bg-destructive/15 hover:text-destructive"
    :title="t('files.viewer.changedOnDiskHint')"
    :aria-label="t('files.viewer.changedOnDiskHint')"
    :disabled="reloading"
    @click="onClick"
  >
    <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': reloading }" />
    <span>{{ t('files.viewer.changedOnDisk') }}</span>
  </Button>
  <Button
    v-else
    variant="ghost"
    size="icon-sm"
    class="shrink-0"
    :title="t('files.viewer.reloadFromDisk')"
    :aria-label="t('files.viewer.reloadFromDisk')"
    :disabled="reloading"
    @click="onClick"
  >
    <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': reloading }" />
  </Button>
</template>
