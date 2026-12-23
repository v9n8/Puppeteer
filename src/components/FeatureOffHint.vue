<script setup lang="ts">
// "Turn on in Features": shown where an entry is missing because its feature
// is off, so the user can find the switch instead of hunting for it. The
// tooltip says where the switch lives; the click opens Settings › Features on
// it, in whichever window Settings lives (useOpenFeatures). Nothing renders
// while every feature is on or the tree has not loaded.
import { computed, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowRight } from 'lucide-vue-next'
import { Button, InfoTip } from '@/components/ui'
import { useOpenFeatures } from '@/composables/useOpenFeatures'
import { featureHintPath, switchesToFlip } from '@/lib/featureHint'
import { useFeaturesStore } from '@/stores/features'

const props = defineProps<{
  /** Gate ids of the missing entry; `a|b` is off only when both are. */
  features: string[]
}>()
/** Emitted before Settings opens, so the parent can close its dropdown or popover. */
const emit = defineEmits<{ navigate: [] }>()

const { t } = useI18n()
const store = useFeaturesStore()
const openFeatures = useOpenFeatures()
const descId = useId()

const flip = computed(() => (store.loaded ? switchesToFlip(store.tree, props.features) : []))

/** Path lines under the caption: `base › module`, then that module's switch names. */
const pathLines = computed(() => {
  const { base, groups } = featureHintPath(flip.value, t)
  return groups.flatMap((g) => [`${base} › ${g.module}`, ...(g.switches.length ? [g.switches.join(', ')] : [])])
})
const tipText = computed(() => [t('features.hint.location'), ...pathLines.value].join('\n'))

function go() {
  emit('navigate')
  openFeatures(flip.value)
}
</script>

<template>
  <span v-if="flip.length" class="inline-flex">
    <InfoTip :text="tipText">
      <template #trigger>
        <!-- InfoTip only points at its tip while open; the hidden copy keeps the path in the button's description without being read twice in browse mode. -->
        <Button
          variant="tinted"
          size="sm"
          :aria-describedby="descId"
          @click="go"
        >
          {{ t('features.hint.turnOn') }}
          <ArrowRight class="h-3.5 w-3.5" />
        </Button>
      </template>
      <template #content>
        <span class="block text-2xs text-muted-foreground">{{ t('features.hint.location') }}</span>
        <span v-for="(line, i) in pathLines" :key="i" class="block">{{ line }}</span>
      </template>
    </InfoTip>
    <span :id="descId" hidden>{{ tipText }}</span>
  </span>
</template>
