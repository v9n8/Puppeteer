<script setup lang="ts">
// "Compare across models": 2–4 engine / model pairs (effort optional) and one
// prompt. Each pair runs in its own worktree from the project's HEAD; the
// backend refuses a project that cannot branch, and the form says why first.
// Start opens the Compare screen at once; setups and starts go on behind it.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Plus, X } from 'lucide-vue-next'
import { AppSelect, Banner, Button, Modal, Spinner, Textarea } from '@/components/ui'
import FeatureOffHint from '@/components/FeatureOffHint.vue'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { effortLevelsFor } from '@/lib/engineOptions'
import { parsePick, pickValue } from '@/lib/sessionSelection'
import { WORKTREE_FEATURE } from '@/lib/worktreeScripts'
import {
  CMD_PREPARE_COMPARE, CMD_START_COMPARE, MAX_MEMBERS, compareGate, costWarning, engineName, memberSpecs,
  validateCompareForm, type CompareMemberDraft, type ComparePrep,
} from '@/lib/compareGroup'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { useRunsStore } from '@/stores/runs'
import { useFeaturesStore } from '@/stores/features'
import { useCompareDialog } from './useCompareDialog'

const props = defineProps<{ open: boolean; projectId: string }>()
const emit = defineEmits<{ close: [] }>()

const { t } = useI18n()
const catalog = useModelCatalogStore()
const runsStore = useRunsStore()
const features = useFeaturesStore()
const { openCompare } = useCompareDialog()

const ENGINES = ['claude', 'codex'] as const

const prompt = ref('')
const members = ref<CompareMemberDraft[]>([])
const prep = ref<ComparePrep | null>(null)
const error = ref('')
const starting = ref(false)

function defaultMembers(): CompareMemberDraft[] {
  return [
    { engine: 'claude', model: null, effort: null },
    { engine: 'codex', model: null, effort: null },
  ]
}

watch(() => [props.open, props.projectId] as const, async ([open, projectId]) => {
  if (!open) return
  prompt.value = ''
  members.value = defaultMembers()
  error.value = ''
  prep.value = null
  void catalog.ensureLoaded()
  try {
    prep.value = await invoke<ComparePrep>(CMD_PREPARE_COMPARE, { projectId })
    // The backend saw the switch off; this window's store may not have yet, and
    // the banner's button only shows once the store agrees.
    if (prep.value.unavailable === 'feature_off') void features.refresh()
  } catch (e) {
    error.value = errorText(e, t)
  }
}, { immediate: true })

// Each engine's default first ('claude:' = no model), then the models its account found.
const modelOptions = computed(() => ENGINES.flatMap((engine) => [
  { value: pickValue(engine, ''), label: t('compare.start.engineDefault', { engine: engineName(engine) }) },
  ...catalog.offered(engine, null, props.projectId).map((o) => ({
    value: pickValue(engine, o.value),
    label: `${engineName(engine)} · ${o.label}`,
  })),
]))

function modelValue(m: CompareMemberDraft): string {
  return pickValue(m.engine === 'codex' ? 'codex' : 'claude', m.model ?? '')
}

function setModel(i: number, value: string) {
  const pick = parsePick(value)
  if (!pick) return
  const m = members.value[i]
  const levels = effortLevelsFor(pick.engine, pick.model || null) as string[]
  members.value[i] = {
    engine: pick.engine,
    model: pick.model || null,
    effort: m.effort && levels.includes(m.effort) ? m.effort : null,
  }
}

function effortOptions(m: CompareMemberDraft) {
  return [
    { value: '', label: t('compare.start.defaultEffort') },
    ...effortLevelsFor(m.engine, m.model).map((level) => ({ value: level, label: level })),
  ]
}

function setEffort(i: number, value: string) {
  members.value[i] = { ...members.value[i], effort: value || null }
}

function addMember() {
  if (members.value.length < MAX_MEMBERS) members.value.push({ engine: 'claude', model: null, effort: null })
}

function removeMember(i: number) {
  members.value.splice(i, 1)
}

const gate = computed(() => compareGate(true, prep.value))
const check = computed(() => validateCompareForm({ prompt: prompt.value, members: members.value }))
const offReason = computed(() => {
  if (gate.value.disabledReasonKey) return t(gate.value.disabledReasonKey)
  if (prep.value?.unavailable === 'feature_off') return t('compare.gate.featureOff')
  return check.value.reasonKey ? t(check.value.reasonKey) : ''
})
const warning = computed(() => costWarning(members.value, prep.value, t))

async function start() {
  if (offReason.value || starting.value) return
  starting.value = true
  error.value = ''
  try {
    const started = await invoke<{ group_id: string; run_ids: string[] }>(CMD_START_COMPARE, {
      projectId: props.projectId,
      prompt: prompt.value,
      members: memberSpecs(members.value),
    })
    void runsStore.fetchRuns(props.projectId)
    emit('close')
    openCompare(started.group_id)
  } catch (e) {
    error.value = errorText(e, t)
  } finally {
    starting.value = false
  }
}
</script>

<template>
  <Modal :open="open" size="lg" :title="t('compare.start.title')" :dismiss-on-overlay="false" @close="emit('close')">
    <div class="flex flex-col gap-3 px-4 py-3 text-[13px]">
      <Banner v-if="gate.disabledReasonKey" tone="info">{{ t(gate.disabledReasonKey) }}</Banner>
      <Banner v-else-if="prep?.unavailable === 'feature_off'" tone="info">
        {{ t('compare.gate.worktreeOff') }}
        <template #actions>
          <FeatureOffHint :features="[WORKTREE_FEATURE]" @navigate="emit('close')" />
        </template>
      </Banner>
      <p class="text-muted-foreground">{{ t('compare.start.intro') }}</p>
      <ul class="flex flex-col gap-2">
        <li v-for="(m, i) in members" :key="i" class="flex items-center gap-2">
          <span class="w-5 shrink-0 text-right text-xs text-muted-foreground">{{ i + 1 }}</span>
          <AppSelect
            class="min-w-0 flex-1"
            size="sm"
            :model-value="modelValue(m)"
            :options="modelOptions"
            :aria-label="t('compare.start.model')"
            @update:model-value="setModel(i, $event)"
          />
          <AppSelect
            v-if="effortLevelsFor(m.engine, m.model).length > 0"
            class="w-36 shrink-0"
            size="sm"
            :model-value="m.effort ?? ''"
            :options="effortOptions(m)"
            :aria-label="t('compare.start.effort')"
            @update:model-value="setEffort(i, $event)"
          />
          <Button
            variant="ghost"
            size="icon-xs"
            :title="t('compare.start.removePair')"
            :aria-label="t('compare.start.removePair')"
            @click="removeMember(i)"
          >
            <X class="h-3.5 w-3.5" />
          </Button>
        </li>
      </ul>
      <div>
        <Button variant="outline" size="sm" :disabled="members.length >= MAX_MEMBERS" @click="addMember">
          <Plus class="h-3.5 w-3.5" />
          {{ t('compare.start.addPair') }}
        </Button>
      </div>
      <Textarea v-model="prompt" rows="5" :placeholder="t('compare.start.promptPlaceholder')" />
      <Banner tone="warning">{{ warning }}</Banner>
      <Banner v-if="error" tone="destructive">{{ error }}</Banner>
    </div>
    <template #footer>
      <Button variant="outline" @click="emit('close')">{{ t('common.cancel') }}</Button>
      <!-- A disabled Button takes no hover, so the wrapper carries the reason. -->
      <span class="inline-flex" :title="offReason || undefined">
        <Button :disabled="!!offReason || starting" @click="start">
          <Spinner v-if="starting" />
          {{ t('compare.start.start') }}
        </Button>
      </span>
    </template>
  </Modal>
</template>
