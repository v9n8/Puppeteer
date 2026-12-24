<script setup lang="ts">
// The picker's engine rail: one tab per engine with a model to offer, a dot on
// the engine in use, a bar on the one viewed. The other engine of a Session
// that already ran stays visible but disabled, with the reason on hover and on
// keyboard focus (InfoTip), so it keeps no `disabled` attribute: a disabled
// button cannot take focus. Plain toggle buttons, not a tablist: the tab
// pattern needs arrow-key roving and a tabpanel for two buttons.
import { useI18n } from 'vue-i18n'
import InfoTip from '@/components/ui/InfoTip.vue'
import { engineLabel } from '@/lib/skillRows'
import type { PickerEngine, PickerRailTab } from '@/lib/modelPicker'
import EngineMark from '../EngineMark.vue'

defineProps<{ tabs: readonly PickerRailTab[]; view: PickerEngine; engine: PickerEngine }>()
const emit = defineEmits<{ view: [engine: PickerEngine] }>()

const { t } = useI18n()

const TAB = 'relative grid h-8 w-8 place-items-center rounded-md focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'

function pick(tab: PickerRailTab) {
  if (tab.disabled) return
  emit('view', tab.engine)
}
</script>

<template>
  <div role="group" :aria-label="t('modelPicker.engines')" class="flex flex-col items-center gap-1 border-r border-border py-2">
    <template v-for="tab in tabs" :key="tab.engine">
      <InfoTip v-if="tab.disabled" :text="t('modelPicker.engineLocked', { engine: engineLabel(engine), other: engineLabel(tab.engine) })">
        <template #trigger="{ describedby }">
          <button
            type="button"
            :class="TAB"
            class="cursor-not-allowed"
            aria-disabled="true"
            aria-pressed="false"
            :aria-label="engineLabel(tab.engine)"
            :aria-describedby="describedby"
            @click="pick(tab)"
          >
            <EngineMark :engine="tab.engine" class="h-[18px] w-[18px] opacity-40 grayscale" />
          </button>
        </template>
      </InfoTip>
      <button
        v-else
        type="button"
        :class="[TAB, view === tab.engine ? 'bg-muted' : 'hover:bg-accent']"
        :aria-pressed="view === tab.engine"
        :aria-label="engineLabel(tab.engine)"
        :title="engineLabel(tab.engine)"
        @click="pick(tab)"
      >
        <EngineMark :engine="tab.engine" class="h-[18px] w-[18px]" />
        <span
          v-if="tab.inUse"
          class="absolute bottom-0.5 right-0.5 h-1.5 w-1.5 rounded-full bg-success ring-2 ring-popover"
          aria-hidden="true"
        />
        <span v-if="view === tab.engine" class="absolute -right-[7px] bottom-1.5 top-1.5 w-[3px] rounded-sm bg-primary" aria-hidden="true" />
      </button>
    </template>
  </div>
</template>
