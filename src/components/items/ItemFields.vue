<script setup lang="ts">
// A note's properties at the top of the Notes detail body, each a label over its
// field, in NoteFieldRow's grid: the project, then the work fields (status,
// priority, deadline). Every change saves at once (the pane writes it), no edit mode.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { FormField } from '@/components/ui'
import ProjectSelect from '@/components/ProjectSelect.vue'
import NoteFieldRow from '@/components/notes/NoteFieldRow.vue'
import { workFields, type NoteFieldsPatch } from '@/lib/noteWork'
import type { Note } from '@/stores/notes'

const props = defineProps<{ item: Note }>()

const emit = defineEmits<{
  setProject: [projectId: string | null]
  setFields: [patch: NoteFieldsPatch]
}>()

const { t } = useI18n()

const fields = computed(() => workFields(props.item))
</script>

<template>
  <div class="shrink-0 border-b border-border/60 px-5 py-3">
    <NoteFieldRow :fields="fields" @patch="emit('setFields', $event)">
      <template #project>
        <FormField :label="t('item.fieldProject')">
          <ProjectSelect
            :model-value="item.project_id"
            variant="outline"
            size="sm"
            @update:model-value="emit('setProject', $event)"
          />
        </FormField>
      </template>
    </NoteFieldRow>
  </div>
</template>
