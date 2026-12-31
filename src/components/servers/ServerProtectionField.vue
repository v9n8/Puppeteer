<script setup lang="ts">
// "Protection" section of a server's form (ServerConfigForm): the Production
// switch and what it does and does not do. A draft field like the others: it is
// saved with the form.
import { useI18n } from 'vue-i18n'
import { ToggleSwitch } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'

const props = defineProps<{ modelValue: boolean }>()
const emit = defineEmits<{ 'update:modelValue': [value: boolean] }>()
const { t } = useI18n()
</script>

<template>
  <DetailSection :title="t('servers.protection.title')">
    <div class="flex items-center gap-3">
      <ToggleSwitch
        size="md"
        :checked="props.modelValue"
        :label="t('servers.protection.toggle')"
        @toggle="emit('update:modelValue', !props.modelValue)"
      />
      <!-- The switch carries the name; the text is hidden from screen readers so it is read once. -->
      <span class="text-sm text-foreground" aria-hidden="true">{{ t('servers.protection.toggle') }}</span>
    </div>
    <div class="space-y-1 text-2xs text-muted-foreground">
      <p>{{ t('servers.protection.hint') }}</p>
      <p>{{ t('servers.protection.codex') }}</p>
      <p>{{ t('servers.protection.running') }}</p>
      <p>{{ t('servers.protection.limit') }}</p>
    </div>
  </DetailSection>
</template>
