<script setup lang="ts">
// The file viewer's encoding picker (toolbar): "Auto (<detected>)" plus the
// encodings of lib/viewerEncoding. Shared by the code and large-text views;
// the shell re-reads (or the large-text renderer re-indexes) on a choice.
import { useI18n } from 'vue-i18n'
import { Check } from 'lucide-vue-next'
import { Button, DropdownItem, DropdownMenu } from '@/components/ui'
import { ENCODINGS } from '@/lib/viewerEncoding'

defineProps<{
  /** Encoding the text is shown in. */
  inUse: string
  /** What detection picked. */
  detected: string
  /** The user's choice; null = Auto. */
  choice: string | null
}>()
const emit = defineEmits<{ choose: [name: string | null] }>()

const { t } = useI18n()
</script>

<template>
  <DropdownMenu align="right">
    <template #trigger>
      <Button variant="ghost" size="xs" class="shrink-0 font-mono" :title="t('files.viewer.encoding')" :aria-label="t('files.viewer.encoding')">
        {{ choice ?? inUse }}
      </Button>
    </template>
    <DropdownItem data-encoding="" @click="emit('choose', null)">
      <Check class="h-3.5 w-3.5" :class="choice === null ? '' : 'invisible'" />
      {{ t('files.viewer.encodingAuto', { name: detected }) }}
    </DropdownItem>
    <DropdownItem v-for="name in ENCODINGS" :key="name" :data-encoding="name" @click="emit('choose', name)">
      <Check class="h-3.5 w-3.5" :class="choice === name ? '' : 'invisible'" />
      {{ name }}
    </DropdownItem>
  </DropdownMenu>
</template>
