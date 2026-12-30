<script setup lang="ts">
// The composer MCP button's popover (UX-27, RunComposerMcp): the session's MCP servers,
// switched off for this session only. A session may only narrow: a server off
// for the project or app-wide shows locked. Only what the user changes here is
// stored, so a server they leave alone keeps following the project. The engines load MCP when their process starts,
// so a change reaches the session from its next start or resume.
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Server, RotateCcw } from 'lucide-vue-next'
import { Badge, Banner, InfoTip, SectionLabel, Skeleton, ToggleSwitch } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useMcpServersStore, type RunMcpEntry } from '@/stores/mcpServers'
import { backendErrorText } from '@/lib/backendError'

const props = defineProps<{ runId: string; running: boolean }>()

const { t } = useI18n()
const { confirm } = useConfirm()
const mcpStore = useMcpServersStore()

const entries = ref<RunMcpEntry[]>([])
const loading = ref(false)
const error = ref<string | null>(null)
/** The key being saved, or `*` while resetting them all. */
const saving = ref<string | null>(null)

const overridden = computed(() => entries.value.filter((e) => e.source === 'override'))

async function load() {
  const runId = props.runId
  loading.value = true
  error.value = null
  try {
    const list = await mcpStore.listForRun(runId)
    if (runId === props.runId) entries.value = list
  } catch (e) {
    error.value = t('run.mcpLoadFailed', { error: backendErrorText(e, t) })
  } finally {
    loading.value = false
  }
}

async function toggle(entry: RunMcpEntry) {
  if (saving.value) return
  saving.value = entry.key
  error.value = null
  try {
    entries.value = await mcpStore.setRunOverride(props.runId, entry.key, !entry.enabled)
  } catch (e) {
    error.value = t('run.mcpSaveFailed', { error: backendErrorText(e, t) })
  } finally {
    saving.value = null
  }
}

function switchLabel(entry: RunMcpEntry) {
  if (entry.locked_by === 'app') return t('run.mcpLockedApp')
  if (entry.locked_by === 'project') return t('run.mcpLockedProject')
  return entry.enabled ? t('run.mcpTurnOff', { name: entry.name }) : t('run.mcpTurnOn', { name: entry.name })
}

async function resetToProject() {
  if (saving.value) return
  const ok = await confirm({
    title: t('run.mcpReset'),
    message: t('run.mcpResetAsk'),
    confirmLabel: t('run.mcpReset'),
    variant: 'primary',
  })
  if (!ok) return
  saving.value = '*'
  error.value = null
  try {
    for (const entry of overridden.value) {
      entries.value = await mcpStore.setRunOverride(props.runId, entry.key, null)
    }
  } catch (e) {
    error.value = t('run.mcpSaveFailed', { error: backendErrorText(e, t) })
  } finally {
    saving.value = null
  }
}

onMounted(load)
watch(() => props.runId, load)
// A server added, edited or removed in another window.
watch(() => mcpStore.revision, load)
</script>

<template>
  <div class="space-y-1.5">
    <SectionLabel as="div">
      <span class="flex items-center gap-1.5">
        <Server class="h-3 w-3 shrink-0" />
        {{ t('run.mcpSetting') }}
        <InfoTip :text="running ? t('run.mcpAppliesAfterRun') : t('run.mcpAppliesNextMessage')" />
      </span>
      <template #actions>
        <button
          v-if="overridden.length"
          type="button"
          class="inline-flex items-center gap-1 text-2xs text-primary hover:underline disabled:opacity-50"
          :disabled="saving !== null"
          :title="t('run.mcpResetTitle')"
          @click="resetToProject"
        >
          <RotateCcw class="h-3 w-3" />
          {{ t('run.mcpReset') }}
        </button>
      </template>
    </SectionLabel>
    <div v-if="loading && !entries.length" class="space-y-1.5 py-1">
      <Skeleton v-for="i in 2" :key="i" class="h-3 w-full rounded" />
    </div>
    <p v-else-if="!entries.length && !error" class="text-2xs text-muted-foreground">{{ t('run.mcpEmpty') }}</p>
    <ul v-else class="max-h-44 overflow-y-auto -mx-1">
      <li
        v-for="entry in entries"
        :key="entry.key"
        class="flex items-center gap-2 rounded px-1 py-1"
      >
        <span class="min-w-0 flex-1 flex items-center gap-1 flex-wrap">
          <span
            class="truncate font-mono text-xs"
            :class="entry.available ? 'text-foreground' : 'text-muted-foreground line-through'"
            :title="entry.description || entry.name"
          >{{ entry.name }}</span>
          <Badge
            v-if="entry.source === 'override'"
            tone="info"
            size="xs"
            class="shrink-0"
            :title="t('run.mcpOverrideOffTitle')"
          >{{ t('run.mcpOverride') }}</Badge>
          <Badge
            v-if="!entry.available"
            tone="neutral"
            size="xs"
            class="shrink-0"
            :title="t('run.mcpUnavailableTitle')"
          >{{ t('run.mcpUnavailable') }}</Badge>
        </span>
        <ToggleSwitch
          :checked="entry.enabled"
          :disabled="saving !== null || entry.locked_by !== null"
          :loading="saving === entry.key"
          :label="switchLabel(entry)"
          @toggle="toggle(entry)"
        />
      </li>
    </ul>
    <Banner v-if="error" tone="destructive">{{ error }}</Banner>
  </div>
</template>
