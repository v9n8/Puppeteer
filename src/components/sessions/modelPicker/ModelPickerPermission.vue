<script setup lang="ts">
// The picker footer's permission mode button and its menu: one icon per mode in
// the order given, ★ on the default, then the picked mode's name and what it
// does. A pick keeps the menu open, so the explanation of the new mode shows.
// Bypass and plan keep their colour on the button, as on the picker's button.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronUp, Star } from 'lucide-vue-next'
import { Button } from '@/components/ui'
import { permissionTone, type PickerModeRow } from '@/lib/modelPicker'
import { modeIcon, toneClass } from './modeIcons'

const props = defineProps<{ modes: readonly PickerModeRow[]; mode: string; open: boolean }>()
const emit = defineEmits<{ toggle: []; select: [mode: string] }>()

const { t } = useI18n()

const picked = computed(() => props.modes.find((m) => m.value === props.mode))
const label = computed(() => picked.value?.label ?? t(`run.chipModeShort.${props.mode}`))
const nameOf = (m: PickerModeRow) => (m.isDefault ? `${m.label} · ${t('common.default')}` : m.label)
</script>

<template>
  <Button
    variant="ghost"
    size="chip"
    class="min-w-0 max-w-[60%]"
    data-picker-sub-trigger="mode"
    :title="t('run.chipMode')"
    aria-haspopup="dialog"
    :aria-expanded="open"
    @click="emit('toggle')"
  >
    <!-- The colour sits on the content: the Button primitive keeps its own look. -->
    <span class="inline-flex min-w-0 items-center gap-1.5" :class="toneClass(permissionTone(mode)) || 'text-muted-foreground'">
      <component :is="modeIcon(mode)" class="h-3 w-3 shrink-0" />
      <span class="min-w-0 truncate">{{ label }}</span>
      <component :is="open ? ChevronDown : ChevronUp" class="h-3 w-3 shrink-0" />
    </span>
  </Button>
  <transition
    enter-active-class="transition duration-150 ease-out"
    enter-from-class="opacity-0 translate-y-1"
    leave-active-class="transition duration-100 ease-in"
    leave-to-class="opacity-0 translate-y-1"
  >
    <div
      v-if="open"
      role="dialog"
      :aria-label="t('run.chipMode')"
      class="absolute bottom-full right-2 z-10 mb-1.5 w-[300px] max-w-[calc(100%-1rem)] rounded-md border border-popover-border bg-popover p-2 text-xs shadow-lg shadow-black/20"
    >
      <p class="px-1.5 pb-2 text-2xs font-medium text-muted-foreground">{{ t('run.chipMode') }}</p>
      <div class="grid grid-cols-5 gap-0.5 rounded-md bg-muted p-0.5">
        <button
          v-for="m in modes"
          :key="m.value"
          type="button"
          class="relative grid h-7 place-items-center rounded-sm focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
          :class="m.value === mode
            ? ['bg-card ring-1 ring-input', toneClass(permissionTone(m.value)) || 'text-foreground']
            : 'text-muted-foreground hover:text-foreground'"
          :title="nameOf(m)"
          :aria-label="nameOf(m)"
          :aria-pressed="m.value === mode"
          @click="emit('select', m.value)"
        >
          <component :is="modeIcon(m.value)" class="h-3.5 w-3.5" />
          <Star v-if="m.isDefault" class="absolute right-0.5 top-0.5 h-2 w-2 fill-primary text-primary" aria-hidden="true" />
        </button>
      </div>
      <div class="px-1 pb-0.5 pt-2.5">
        <p class="flex items-center gap-1.5 text-xs font-medium text-foreground">
          {{ label }}
          <span v-if="picked?.isDefault" class="text-2xs font-normal text-muted-foreground">· {{ t('common.default') }}</span>
        </p>
        <p v-if="picked?.tooltip" class="text-muted-foreground">{{ picked.tooltip }}</p>
      </div>
    </div>
  </transition>
</template>
