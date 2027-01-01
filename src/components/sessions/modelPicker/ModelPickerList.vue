<script setup lang="ts">
// The picker's middle column: a search box, then every model of the viewed
// engine in one scrolling list (no paging, no shortcut keys: a row is a button,
// so click, Enter and Space pick it). ★ before the default model as AppSelect
// marks it; the model in use is tinted and ticked. An empty list says why when
// the host knows (`emptyReason`). Under the list, the composer's own hints.
import { useI18n } from 'vue-i18n'
import { Check, Search, Star } from 'lucide-vue-next'
import { modelLabels, type PickerEngine, type PickerModelRow } from '@/lib/modelPicker'
import EngineMark from '../EngineMark.vue'

const props = defineProps<{
  rows: readonly PickerModelRow[]
  query: string
  engine: PickerEngine
  model: string
  disabled: boolean
  nextMessageHint: boolean
  selectionHint: string
  /** Why the engine has no model to list ('' = the list's own text only). */
  emptyReason: string
}>()
const emit = defineEmits<{ 'update:query': [query: string]; select: [row: PickerModelRow] }>()

const { t } = useI18n()

const isCurrent = (row: PickerModelRow) => row.engine === props.engine && row.id === props.model

function pick(row: PickerModelRow) {
  if (!isCurrent(row)) emit('select', row)
}
</script>

<template>
  <div data-picker-section="model" class="flex min-h-0 min-w-0 flex-col border-r border-border">
    <div class="mx-2.5 mb-1 mt-2 flex items-center gap-2 border-b border-border px-1 pb-1.5 text-muted-foreground">
      <Search class="h-3 w-3 shrink-0" />
      <input
        data-model-picker-search
        type="search"
        :value="query"
        :placeholder="t('modelPicker.searchPlaceholder')"
        :aria-label="t('modelPicker.search')"
        class="h-6 min-w-0 flex-1 bg-transparent text-xs text-foreground outline-none placeholder:text-muted-foreground"
        @input="emit('update:query', ($event.target as HTMLInputElement).value)"
      >
    </div>
    <div class="flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-1.5 pb-2 pt-0.5">
      <button
        v-for="row in rows"
        :key="row.id"
        type="button"
        class="flex h-8 w-full shrink-0 items-center gap-2 rounded-md px-2 text-left text-xs text-foreground hover:bg-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-default disabled:opacity-50"
        :class="isCurrent(row) ? 'bg-primary/10 font-medium' : ''"
        :title="row.id"
        :aria-current="isCurrent(row) ? 'true' : undefined"
        :disabled="disabled"
        @click="pick(row)"
      >
        <span class="inline-flex w-3 shrink-0">
          <span v-if="row.isDefault" class="inline-flex" role="img" :title="t('common.default')" :aria-label="t('common.default')">
            <Star class="h-3 w-3 fill-primary text-primary" />
          </span>
        </span>
        <EngineMark :engine="row.engine" class="h-3.5 w-3.5 shrink-0" />
        <span class="min-w-0 truncate">{{ modelLabels(row).full }}</span>
        <Check v-if="isCurrent(row)" class="ml-auto h-3 w-3 shrink-0 text-primary" />
      </button>
      <p v-if="!rows.length" class="px-2 py-3 text-muted-foreground">
        {{ query.trim() ? t('modelPicker.noMatch') : t('modelPicker.noModels') }}
      </p>
      <p v-if="!rows.length && !query.trim() && emptyReason" class="px-2 pb-3 text-2xs text-muted-foreground" data-empty-reason>
        {{ emptyReason }}
      </p>
    </div>
    <p v-if="nextMessageHint" class="px-3 pb-1 text-2xs text-muted-foreground" data-model-next-hint>{{ t('run.modelNextMessageHint') }}</p>
    <p v-if="selectionHint" class="px-3 pb-1.5 text-2xs text-warning" data-selection-hint>{{ selectionHint }}</p>
  </div>
</template>
