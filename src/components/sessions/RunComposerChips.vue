<script setup lang="ts">
// The composer toolbar's Response style chip (UX-26). Model, effort, account and
// permission mode sit in the model picker beside it (useComposerModelPicker).
// When the toolbar is narrow (`compact`, V3-34) the chip keeps its icon only.
// State and defaults: useComposerChips.
import { useI18n } from 'vue-i18n'
import { MessageSquareText } from 'lucide-vue-next'
import AppSelect from '@/components/AppSelect.vue'
import ResponseStyleModal from '@/components/settings/ResponseStyleModal.vue'
import { useRunSession } from './useRunSession'

const props = defineProps<{ compact?: boolean }>()
const { t } = useI18n()

const { styleValue, styleOptions, styleChipLabel, styleChipTitle, projectId, styleDialogOpen, pickStyle, onStyleSaved } = useRunSession()
</script>

<template>
  <AppSelect
    :model-value="styleValue"
    size="xs"
    variant="outline"
    class="shrink-0 [&>button]:gap-1.5 [&>button]:rounded-sm [&>button]:pl-2 max-w-[11rem]"
    :options="styleOptions"
    :trigger-label="props.compact ? '' : styleChipLabel"
    :aria-label="t('run.chipStyle')"
    :title="styleChipTitle"
    @update:model-value="pickStyle"
  >
    <template #leading>
      <MessageSquareText class="h-3 w-3 shrink-0 text-muted-foreground" />
    </template>
  </AppSelect>
  <!-- The chip's "+ Style for this project" row opens it. -->
  <ResponseStyleModal v-model:open="styleDialogOpen" :target="null" :project-id="projectId" @saved="onStyleSaved" />
</template>
