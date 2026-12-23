<script setup lang="ts">
// The picker's effort column: the levels the current model takes, ★ before the
// default, the level in force tinted and ticked. No heading: the column sits
// beside the model it belongs to. Only the engine in use has levels to show
// (the composer knows the levels of its current model only), so the other
// engine's tab asks for a model first.
import { useI18n } from 'vue-i18n'
import { Check, Star } from 'lucide-vue-next'
import { engineLabel } from '@/lib/skillRows'
import type { PickerEffortRow, PickerEngine } from '@/lib/modelPicker'

defineProps<{ efforts: readonly PickerEffortRow[]; effort: string; view: PickerEngine; engine: PickerEngine }>()
const emit = defineEmits<{ select: [level: string] }>()

const { t } = useI18n()
</script>

<template>
  <div data-picker-section="effort" role="group" :aria-label="t('run.chipEffort')" class="flex min-h-0 flex-col gap-px overflow-y-auto px-1.5 py-2">
    <p v-if="view !== engine" class="p-2 text-muted-foreground">{{ t('modelPicker.effortPickModel', { engine: engineLabel(view) }) }}</p>
    <p v-else-if="!efforts.length" class="p-2 text-muted-foreground">{{ t('run.slashNoEffort') }}</p>
    <template v-else>
      <button
        v-for="row in efforts"
        :key="row.value"
        type="button"
        class="flex min-h-8 w-full shrink-0 items-center gap-2 rounded-md px-2 py-1 text-left text-xs text-foreground hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
        :class="row.value === effort ? 'bg-primary/10 font-medium' : ''"
        :title="row.description"
        :aria-current="row.value === effort ? 'true' : undefined"
        @click="emit('select', row.value)"
      >
        <span class="inline-flex w-3 shrink-0">
          <span v-if="row.isDefault" class="inline-flex" role="img" :title="t('common.default')" :aria-label="t('common.default')">
            <Star class="h-3 w-3 fill-primary text-primary" />
          </span>
        </span>
        <span class="flex min-w-0 flex-col">
          <span class="truncate">{{ row.label }}</span>
          <span v-if="row.description" class="truncate text-2xs font-normal text-muted-foreground">{{ row.description }}</span>
        </span>
        <Check v-if="row.value === effort" class="ml-auto h-3 w-3 shrink-0 text-primary" />
      </button>
    </template>
  </div>
</template>
