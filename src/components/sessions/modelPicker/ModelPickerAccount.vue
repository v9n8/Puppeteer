<script setup lang="ts">
// The picker footer's Account button and its menu: the accounts of the engine
// viewed on the rail, with the composer account menu's rows as they are
// (lib/accountMenu: ✓ current, ★ default, expired and locked rows with the
// reason in view). The current row is tinted too. The parent owns which
// footer menu is open.
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { Check, ChevronDown, ChevronUp, Lock, Star, UserCircle } from 'lucide-vue-next'
import { Button, DropdownLabel } from '@/components/ui'
import { accountReasonId } from '@/lib/accountMenu'
import { engineLabel } from '@/lib/skillRows'
import type { PickerAccountRow, PickerEngine } from '@/lib/modelPicker'

const props = defineProps<{
  rows: readonly PickerAccountRow[]
  engine: PickerEngine
  model: string
  open: boolean
  disabled: boolean
}>()
const emit = defineEmits<{ toggle: []; select: [pick: string] }>()

const { t } = useI18n()

const current = computed(() => props.rows.find((a) => a.isCurrent)?.label ?? '')
const heading = computed(() => t('run.accountMenu.heading', { engine: engineLabel(props.engine) }))

// A locked row's reason (lib/accountMenu `reasonKey`) is its accessible description.
const menuId = useId()
const reasonIdOf = (i: number) => accountReasonId(menuId, i)

function onRow(a: PickerAccountRow) {
  if (a.pick !== null) emit('select', a.pick)
  else if (!a.expired && !a.unavailable) emit('toggle')
}
</script>

<template>
  <Button
    variant="outline"
    size="chip"
    class="min-w-0 max-w-[60%]"
    data-picker-sub-trigger="account"
    :title="heading"
    aria-haspopup="dialog"
    :aria-expanded="open"
    :disabled="disabled"
    @click="emit('toggle')"
  >
    <UserCircle class="h-3 w-3 shrink-0" />
    <span class="min-w-0 truncate">{{ current }}</span>
    <component :is="open ? ChevronDown : ChevronUp" class="h-3 w-3 shrink-0 text-muted-foreground" />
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
      :aria-label="heading"
      class="absolute bottom-full left-2 z-10 mb-1.5 w-[300px] max-w-[calc(100%-1rem)] rounded-md border border-popover-border bg-popover p-1 text-xs shadow-lg shadow-black/20"
    >
      <div class="px-2 pb-1 pt-1">
        <DropdownLabel>{{ heading }}</DropdownLabel>
      </div>
      <ul class="max-h-60 overflow-y-auto">
        <li v-for="(a, i) in rows" :key="a.value ?? a.label">
          <component
            :is="a.value === null ? 'div' : 'button'"
            :type="a.value === null ? undefined : 'button'"
            class="flex h-8 w-full items-center gap-2 rounded px-2 text-left focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            :class="[
              a.isCurrent ? 'bg-primary/10 font-medium' : '',
              a.value === null
                ? ''
                : a.expired || a.unavailable
                  ? 'cursor-not-allowed opacity-60'
                  : 'cursor-pointer hover:bg-accent disabled:cursor-default disabled:opacity-50 disabled:hover:bg-transparent',
            ]"
            :title="a.expired ? t('run.accountMenu.expired') : a.label"
            :disabled="a.value === null ? undefined : disabled"
            :aria-current="a.isCurrent ? 'true' : undefined"
            :aria-disabled="a.expired || a.unavailable ? 'true' : undefined"
            :aria-describedby="a.reasonKey ? reasonIdOf(i) : undefined"
            @click="onRow(a)"
          >
            <Lock v-if="a.expired" class="h-3 w-3 shrink-0 text-warning" />
            <Check v-else class="h-3 w-3 shrink-0 text-primary icon-tick" :class="a.isCurrent ? 'opacity-100' : 'opacity-0'" />
            <span class="flex min-w-0 items-center gap-1">
              <span v-if="a.isDefault" class="inline-flex shrink-0" role="img" :title="t('common.default')" :aria-label="t('common.default')">
                <Star class="h-3 w-3 fill-primary text-primary" />
              </span>
              <span class="min-w-0 truncate">{{ a.label }}</span>
            </span>
            <span class="flex-1" />
            <span v-if="a.expired" class="shrink-0 text-2xs text-warning">{{ t('run.accountMenu.expiredShort') }}</span>
          </component>
          <!-- Visible text, not a hover title: keyboard users read it too. -->
          <p v-if="a.reasonKey" :id="reasonIdOf(i)" class="pb-1 pl-7 pr-2 text-muted-foreground">{{ t(a.reasonKey, { model }) }}</p>
        </li>
      </ul>
    </div>
  </transition>
</template>
