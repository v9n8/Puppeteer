<script setup lang="ts">
// Settings › Channels: one switch per enabled thread source (today Slack only),
// "Translate new threads from this source". It sets the translate default a new
// thread takes; threads already added keep their own switch (thread header).
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ToggleSwitch } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useSlackText } from '@/components/slack/useSlackText'
import { errorCode, useSlackThreadsStore } from '@/stores/slackThreads'
import type { ChannelType } from '@/lib/channelTypes'

const props = defineProps<{
  /** The enabled channel types; one switch per distinct source. */
  types: readonly ChannelType[]
}>()

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const { errorText } = useSlackText()
const store = useSlackThreadsStore()

const sources = computed(() => {
  const seen = new Map<string, ChannelType>()
  for (const def of props.types) if (!seen.has(def.source)) seen.set(def.source, def)
  return [...seen.values()]
})
// One text per source, so screen readers tell the switches apart.
const switchLabel = (def: ChannelType) => t('channels.translateDefault', { source: t(def.labelKey) })
const defaults = ref<Record<string, boolean>>({})
const saving = ref<Record<string, boolean>>({})

async function load() {
  // Nothing rendered, nothing to ask (with every source off the command refuses).
  if (!sources.value.length) return
  try {
    defaults.value = Object.fromEntries((await store.loadTranslateDefaults()).map((d) => [d.source, d.on]))
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: errorText(code, detail) })
  }
}
watch(() => sources.value.map((d) => d.source).join('|'), load, { immediate: true })

async function toggle(source: string) {
  const on = !defaults.value[source]
  saving.value = { ...saving.value, [source]: true }
  try {
    await store.setTranslateDefault(source, on)
    defaults.value = { ...defaults.value, [source]: on }
  } catch (e) {
    const { code, detail } = errorCode(e)
    toastError(e, { fallback: errorText(code, detail) })
  } finally {
    saving.value = { ...saving.value, [source]: false }
  }
}
</script>

<template>
  <div v-if="sources.length" class="space-y-2" data-settings-id="channels-translate-default">
    <div v-for="def in sources" :key="def.source" class="flex items-center gap-3">
      <component :is="def.icon" class="h-4 w-4 shrink-0 text-muted-foreground" />
      <span class="min-w-0 flex-1 truncate text-xs">{{ switchLabel(def) }}</span>
      <ToggleSwitch
        size="md"
        :checked="defaults[def.source] ?? false"
        :loading="saving[def.source]"
        :disabled="saving[def.source] || defaults[def.source] === undefined"
        :label="switchLabel(def)"
        @toggle="toggle(def.source)"
      />
    </div>
  </div>
</template>
