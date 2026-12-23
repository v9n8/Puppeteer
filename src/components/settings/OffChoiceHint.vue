<script setup lang="ts">
// The tail of an "Add …" menu: which types are hidden because their switch is
// off, and the button to that switch (FeatureOffHint). Renders nothing while
// every type is on, so the menu stays exactly as it was. No `navigate` handler:
// the button's click bubbles to the dropdown panel, which closes on any click.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { DropdownSeparator } from '@/components/ui'
import FeatureOffHint from '@/components/FeatureOffHint.vue'
import { offChoices, type OffChoiceType } from '@/lib/offChoiceHint'
import { useFeaturesStore } from '@/stores/features'

const props = defineProps<{
  /** The menu's whole registry (enabled or not), in its order. */
  types: readonly OffChoiceType[]
}>()

const { t } = useI18n()
const features = useFeaturesStore()

const off = computed(() => offChoices(props.types, features.tree))
const text = computed(() => {
  const names = off.value.labelKeys.map((k) => t(k))
  return t('offChoice.off', { list: names.join(', ') }, names.length)
})
</script>

<template>
  <div v-if="off.features.length">
    <DropdownSeparator />
    <div class="space-y-1.5 px-2.5 py-1.5">
      <p class="text-2xs text-muted-foreground">{{ text }}</p>
      <FeatureOffHint :features="off.features" />
    </div>
  </div>
</template>
