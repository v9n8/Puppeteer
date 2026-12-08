<script setup lang="ts">
// A note's work fields as one row of labelled controls: Status · Priority · Deadline.
// Shared by regular notes (ItemFields) and secret notes (SecretNoteHeader). Every
// pick emits a patch of the keys that changed, so the host saves at once — there
// is no edit mode. "None" on Status / Priority clears the field (null); the
// deadline's × buttons clear the date (and with it the time) or the time alone.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AppSelect } from '@/components/ui'
import DeadlineField from '@/components/notes/DeadlineField.vue'
import {
  NOTE_PRIORITIES,
  NOTE_STATUSES,
  patchFor,
  type NoteFieldsPatch,
  type NotePriority,
  type NoteStatus,
  type NoteWorkFields,
} from '@/lib/noteWork'

const props = withDefaults(defineProps<{
  fields: NoteWorkFields
  disabled?: boolean
}>(), {
  disabled: false,
})

const emit = defineEmits<{ patch: [patch: NoteFieldsPatch] }>()

const { t } = useI18n()

// AppSelect speaks strings: '' stands for "not set".
const NONE = ''

const statusOptions = computed(() => [
  { value: NONE, label: t('noteFields.statuses.none') },
  ...NOTE_STATUSES.map((s) => ({ value: s, label: t(`noteFields.statuses.${s}`) })),
])

const priorityOptions = computed(() => [
  { value: NONE, label: t('noteFields.priorities.none') },
  ...NOTE_PRIORITIES.map((p) => ({ value: String(p), label: t(`noteFields.priorities.p${p}`) })),
])

/** The priority dot: the same colours as the notes list rows. */
const PRIORITY_DOT: Record<NotePriority, string> = {
  1: 'bg-destructive',
  2: 'bg-warning',
  3: 'bg-muted-foreground',
}

function change(next: Partial<NoteWorkFields>) {
  const patch = patchFor(props.fields, { ...props.fields, ...next })
  if (Object.keys(patch).length) emit('patch', patch)
}

function setStatus(value: string) {
  change({ status: (value || null) as NoteStatus | null })
}

function setPriority(value: string) {
  change({ priority: value ? (Number(value) as NotePriority) : null })
}
</script>

<template>
  <div class="flex flex-wrap items-end gap-x-2.5 gap-y-2">
    <div class="w-44 min-w-0 space-y-1">
      <label class="block text-2xs font-medium text-muted-foreground">{{ t('noteFields.status') }}</label>
      <AppSelect
        :model-value="fields.status ?? NONE"
        :options="statusOptions"
        variant="outline"
        size="sm"
        :disabled="disabled"
        :aria-label="t('noteFields.status')"
        @update:model-value="setStatus"
      />
    </div>
    <div class="w-32 min-w-0 space-y-1">
      <label class="block text-2xs font-medium text-muted-foreground">{{ t('noteFields.priority') }}</label>
      <AppSelect
        :model-value="fields.priority === null ? NONE : String(fields.priority)"
        :options="priorityOptions"
        variant="outline"
        size="sm"
        :disabled="disabled"
        :aria-label="t('noteFields.priority')"
        @update:model-value="setPriority"
      >
        <template v-if="fields.priority !== null" #leading>
          <span class="h-2 w-2 shrink-0 rounded-full" :class="PRIORITY_DOT[fields.priority]" aria-hidden="true" />
        </template>
      </AppSelect>
    </div>
    <div class="min-w-0 space-y-1">
      <label class="block text-2xs font-medium text-muted-foreground">{{ t('noteFields.deadline') }}</label>
      <DeadlineField
        :due-date="fields.due_date"
        :due-time="fields.due_time"
        :disabled="disabled"
        @change="change"
      />
    </div>
  </div>
</template>
