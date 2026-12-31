<script setup lang="ts">
// Drawer section "What": Project, name and the prompt sent to each new session.
// The drawer owns the form; this section only reports edits (`patch`) and left fields (`touch`).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AppSelect, FormField, Input, Textarea } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { useProjectsStore } from '@/stores/projects'
import type { FormError, ScheduleForm } from '@/lib/schedules'

const props = defineProps<{
  form: ScheduleForm
  shownError: FormError | null
}>()
const emit = defineEmits<{
  patch: [p: Partial<ScheduleForm>]
  touch: [f: FormError]
}>()

const { t } = useI18n()
const projects = useProjectsStore()
const projectOptions = computed(() => projects.projects.map((p) => ({ value: p.id, label: p.name })))

/** The form's one error, shown under the field it belongs to. */
function fieldError(field: FormError): string | null {
  return props.shownError === field ? t(`schedules.formError.${field}`) : null
}

function edit(p: Partial<ScheduleForm>, field: FormError) {
  emit('patch', p)
  emit('touch', field)
}
</script>

<template>
  <DetailSection id="schedule-section-what" :title="t('schedules.section.what')">
    <div class="grid grid-cols-2 gap-3">
      <FormField :label="t('schedules.field.project')" :error="fieldError('project')" @focusout="emit('touch', 'project')">
        <AppSelect :model-value="form.project_id" :options="projectOptions" @update:model-value="edit({ project_id: $event }, 'project')" />
      </FormField>
      <FormField :label="t('schedules.field.name')" :error="fieldError('name')" @focusout="emit('touch', 'name')">
        <Input :model-value="form.name" size="sm" @update:model-value="edit({ name: String($event) }, 'name')" />
      </FormField>
    </div>
    <FormField :label="t('schedules.field.prompt')" :error="fieldError('prompt')" @focusout="emit('touch', 'prompt')">
      <Textarea :model-value="form.prompt" rows="4" @update:model-value="edit({ prompt: $event }, 'prompt')" />
    </FormField>
  </DetailSection>
</template>
