<script setup lang="ts">
// Settings › Model › "Save model changes?" (V3-63): what turns on and off, and
// each default and routing table row the save moves off a model now off. The
// moves come from the `save_enabled_models` dry run, so the text matches what
// "Save" will write; nothing is worked out here.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Banner, Button, Modal } from '@/components/ui'
import { blankTargetKey, defaultChangeEngine, defaultChangePlace, routingMoveLines, type DefaultChange } from '@/lib/modelDefaultsUsage'
import type { RoutingChange } from '@/lib/routing'

const props = defineProps<{
  open: boolean
  summary: { on: string[]; off: string[] }
  changes: DefaultChange[]
  routing: RoutingChange[]
  busy: boolean
}>()

const emit = defineEmits<{
  cancel: []
  confirm: []
  /** A link to the place a change lands in (it closes the dialog without saving). */
  openSection: [id: 'ai' | 'translate']
  openProject: [id: string]
}>()

const { t } = useI18n()

function placeLabel(c: DefaultChange): string {
  const { place } = defaultChangePlace(c)
  if (place === 'project') return t('settings.model.usage.project', { name: c.project_name ?? '' })
  const label = t(`settings.model.usage.${place}`)
  const engine = defaultChangeEngine(c)
  if (engine) return `${label} (${engine === 'claude' ? 'Claude' : 'Codex'})`
  return label
}

// '' = the engine picks, a project follows Settings (the backend writes NULL), a fallback is off,
// a sub-agent runs on the session's model.
function toLabel(c: DefaultChange): string {
  return c.to || t(blankTargetKey(c))
}

function openPlace(c: DefaultChange) {
  const { section } = defaultChangePlace(c)
  if (section) emit('openSection', section)
  else if (c.project_id) emit('openProject', c.project_id)
}

const hasLink = (c: DefaultChange) => !!defaultChangePlace(c).section || !!c.project_id

const routingLines = computed(() => routingMoveLines(props.routing))
</script>

<template>
  <Modal
    :open="open"
    :title="t('settings.model.save.title')"
    size="md"
    :closable="!busy"
    :dismiss-on-overlay="false"
    @close="emit('cancel')"
  >
    <div class="space-y-3 p-4" role="alertdialog" :aria-label="t('settings.model.save.title')">
      <p class="text-sm text-muted-foreground">
        <template v-if="summary.on.length">{{ t('settings.model.save.turnOn', { ids: summary.on.join(', ') }) }}</template>
        <template v-if="summary.on.length && summary.off.length"> · </template>
        <template v-if="summary.off.length">{{ t('settings.model.save.turnOff', { ids: summary.off.join(', ') }) }}</template>
      </p>
      <Banner v-for="(c, i) in changes" :key="i" tone="warning" class="text-sm">
        {{ t('settings.model.save.moved', { from: c.from, place: placeLabel(c), to: toLabel(c) }) }}
        <button
          v-if="hasLink(c)"
          type="button"
          class="cursor-pointer text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-sm"
          @click="openPlace(c)"
        >{{ t('settings.model.save.open', { place: placeLabel(c) }) }}</button>
      </Banner>
      <Banner v-if="routingLines.length" tone="info">
        {{ t('settings.model.save.routing') }}
        <ul class="mt-1 space-y-0.5 font-mono">
          <li v-for="(line, i) in routingLines" :key="i">{{ line }}</li>
        </ul>
      </Banner>
    </div>
    <template #footer>
      <Button variant="outline" :disabled="busy" @click="emit('cancel')">{{ t('settings.model.cancel') }}</Button>
      <Button :disabled="busy" @click="emit('confirm')">
        {{ busy ? t('settings.model.save.saving') : t('settings.model.save.confirm') }}
      </Button>
    </template>
  </Modal>
</template>
