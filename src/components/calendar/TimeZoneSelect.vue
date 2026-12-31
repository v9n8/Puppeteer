<script setup lang="ts">
// The small line under the editor's times: "Ho Chi Minh time (GMT+7) · change
// time zone", plus the event's own times when it runs in another zone.
// "Change time zone" swaps the line for a filter box and the zone list; picking
// one swaps it back. Esc closes the list first, not the editor.
import { computed, nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { onClickOutside } from '@vueuse/core'
import { AppSelect, Input } from '@/components/ui'
import { useEscapeClose } from '@/composables/useEscapeClose'
import { allTimeZones, filterTimeZones, tzOffsetLabel, tzPlace, type OriginalZoneNote } from '@/lib/calendarTimeZone'

const props = defineProps<{
  modelValue: string
  /** The event's start: the offset is the one in force then (DST). */
  at: Date
  original: OriginalZoneNote | null
}>()

const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const { t } = useI18n()

const picking = ref(false)
useEscapeClose(picking)
const filter = ref('')
const filterEl = ref<{ $el?: HTMLElement } | null>(null)
const pickerEl = ref<HTMLElement | null>(null)
// A click elsewhere puts the line back, keeping the zone; the open list is ignored (it is teleported).
onClickOutside(pickerEl, () => { picking.value = false }, { ignore: ['[data-app-select-dropdown]'] })

const ZONES = allTimeZones()

const line = computed(() => t('calendarEditor.tzLine', { place: tzPlace(props.modelValue), offset: tzOffsetLabel(props.modelValue, props.at) }))
const options = computed(() => {
  // The current zone stays listed even when Intl leaves it out (e.g. "UTC").
  const zones = ZONES.includes(props.modelValue) ? ZONES : [props.modelValue, ...ZONES]
  return filterTimeZones(zones, filter.value).map(z => ({
    value: z,
    label: `${z.replace(/_/g, ' ')} (${tzOffsetLabel(z, props.at)})`,
  }))
})

async function open() {
  filter.value = ''
  picking.value = true
  await nextTick()
  filterEl.value?.$el?.focus()
}

function pick(zone: string) {
  emit('update:modelValue', zone)
  picking.value = false
}
</script>

<template>
  <p v-if="!picking" class="pl-7 text-xs text-muted-foreground">
    {{ line }}<template v-if="original"> · {{ t('calendarEditor.tzOriginal', { ...original }) }}</template> ·
    <button
      type="button"
      class="cursor-pointer rounded-sm text-primary hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
      @click="open"
    >
      {{ t('calendarEditor.changeTz') }}
    </button>
  </p>
  <div v-else ref="pickerEl" class="flex items-center gap-2 pl-7">
    <Input
      ref="filterEl"
      v-model="filter"
      size="sm"
      :aria-label="t('calendarEditor.tzFilter')"
      :placeholder="t('calendarEditor.tzFilter')"
      class="w-40"
    />
    <AppSelect
      :model-value="modelValue"
      :options="options"
      size="sm"
      :aria-label="t('calendarEditor.tzSelect')"
      class="min-w-0 flex-1"
      @update:model-value="pick"
    />
  </div>
</template>
