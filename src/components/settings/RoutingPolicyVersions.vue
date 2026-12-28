<script setup lang="ts">
// Settings → "Routing" → policy versions: "Update now", the
// proposal a recompute left while automatic updates are off, and the version
// log — each version's moves with the counts and costs behind them, its full
// text, and "Go back to this version" (asks first; switches automatic updates
// off). Step downs the cost test held back are listed with the proposal. A
// line under the header says when the app recomputes on its own.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useI18n } from 'vue-i18n'
import { History, RefreshCw } from 'lucide-vue-next'
import { Badge, Button, Card, InfoTip, Modal } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import {
  ROUTING_UPDATED_EVENT, changeText, costStepParams, heldReasonKey, proposalHintKey, recomputedToastKey, scheduleParts,
  sourceLabelKey, type RoutingChange, type RoutingPolicies, type RoutingPolicyVersion, type RoutingRecomputed,
} from '@/lib/routing'

// `autoUpdate`: the settings form's switch, so the line follows a flip at once.
const props = defineProps<{ autoUpdate: boolean }>()
// The parent reloads the settings form: going back switched automatic updates off.
const emit = defineEmits<{ reverted: [] }>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()

const policies = ref<RoutingPolicies | null>(null)
const busy = ref(false)
const viewing = ref<RoutingPolicyVersion | null>(null)

async function load() {
  try {
    policies.value = await invoke<RoutingPolicies>('list_routing_policies')
  } catch (e) {
    toastError(e, { summary: t('errors.routing.loadFailed') })
  }
}
onMounted(load)

// A background recompute that made a version moves the last time and the count.
let unlisten: UnlistenFn | null = null
let unmounted = false
onMounted(async () => {
  try {
    const off = await listen(ROUTING_UPDATED_EVENT, () => void load())
    if (unmounted) off()
    else unlisten = off
  } catch {
    // Outside the Tauri shell (browser dev): no background recompute to hear.
  }
})
onBeforeUnmount(() => {
  unmounted = true
  unlisten?.()
})

const scheduleLine = computed(() =>
  policies.value
    ? scheduleParts(policies.value.schedule, props.autoUpdate, t('routing.update.now')).map((p) => t(p.key, p.params)).join(' ')
    : '',
)

async function updateNow() {
  busy.value = true
  try {
    const done = await invoke<RoutingRecomputed>('recompute_routing_policy')
    // A new version is announced by the app-wide notice (useRoutingNotice).
    const key = recomputedToastKey(done)
    if (key) toast.info(t(key))
  } catch (e) {
    toastError(e, { summary: t('errors.routing.updateFailed') })
  } finally {
    // Reload on failure too: the backend stores the recompute time before steps that can still fail.
    await load()
    busy.value = false
  }
}

async function goBack(v: RoutingPolicyVersion) {
  const ok = await confirm({
    title: t('routing.versions.revertTitle', { n: v.version }),
    message: t('routing.versions.revertMessage', { n: v.version }),
    confirmLabel: t('routing.versions.revert'),
    variant: 'primary',
  })
  if (!ok) return
  busy.value = true
  try {
    const created = await invoke<number>('revert_routing_policy', { version: v.version })
    toast.success(t('routing.versions.reverted', { n: created, from: v.version }))
    emit('reverted')
    await load()
  } catch (e) {
    toastError(e, { summary: t('errors.routing.revertFailed') })
  } finally {
    busy.value = false
  }
}

function sourceLabel(source: string): string {
  const key = sourceLabelKey(source)
  return key ? t(key) : source
}

function basisText(c: RoutingChange): string {
  const parts: string[] = []
  if (c.basis) parts.push(t('routing.versions.basis', { ...c.basis }))
  if (c.cost) parts.push(t('routing.cost.step', costStepParams(c.cost)))
  return parts.join(' · ')
}

function heldText(c: RoutingChange): string {
  const key = heldReasonKey(c)
  return key ? t(key) : (c.held ?? '')
}
</script>

<template>
  <Card body-class="p-4 space-y-3">
    <template #header>
      <History class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('routing.versions.title') }}</span>
      <InfoTip :text="t('routing.versions.hint')" />
      <Button class="ml-auto" variant="outline" size="xs" :disabled="busy" data-settings-id="routing-updateNow" @click="updateNow">
        <RefreshCw class="h-3 w-3" />
        {{ t('routing.update.now') }}
      </Button>
    </template>

    <p v-if="scheduleLine" class="text-2xs text-muted-foreground leading-relaxed">{{ scheduleLine }}</p>

    <div
      v-if="policies?.proposal && (policies.proposal.changes.length || policies.proposal.held?.length)"
      class="space-y-1.5 rounded-lg border border-warning/40 bg-warning/5 p-3"
    >
      <template v-if="policies.proposal.changes.length">
        <p class="text-xs font-medium">{{ t('routing.proposal.title', { n: policies.proposal.based_on }) }}</p>
        <ul class="space-y-0.5 text-2xs">
          <li v-for="c in policies.proposal.changes" :key="c.kind">
            <span class="font-mono">{{ changeText(c) }}</span>
            <span v-if="c.basis || c.cost" class="text-muted-foreground"> · {{ basisText(c) }}</span>
          </li>
        </ul>
        <p class="text-2xs text-muted-foreground leading-relaxed">{{ t(proposalHintKey(policies.proposal)) }}</p>
      </template>
      <template v-if="policies.proposal.held?.length">
        <p class="text-xs font-medium">{{ t('routing.cost.held.title') }}</p>
        <ul class="space-y-0.5 text-2xs">
          <li v-for="c in policies.proposal.held" :key="c.kind">
            <span class="font-mono">{{ changeText(c) }}</span>
            <span class="text-muted-foreground"> · {{ heldText(c) }}</span>
          </li>
        </ul>
      </template>
    </div>

    <ul v-if="policies" class="divide-y divide-border/40">
      <li v-for="(v, i) in policies.versions" :key="v.version" class="space-y-1 py-2 first:pt-0 last:pb-0">
        <div class="flex flex-wrap items-center gap-2 text-xs">
          <span class="font-semibold tabular-nums">v{{ v.version }}</span>
          <Badge>{{ sourceLabel(v.source) }}</Badge>
          <Badge v-if="i === 0" tone="primary">{{ t('routing.versions.current') }}</Badge>
          <span class="text-2xs text-muted-foreground">{{ formatDateTime(v.created_at) }}</span>
          <span class="ml-auto flex gap-1.5">
            <Button variant="ghost" size="xs" @click="viewing = v">{{ t('routing.versions.viewText') }}</Button>
            <Button v-if="i > 0" variant="outline" size="xs" :disabled="busy" @click="goBack(v)">
              {{ t('routing.versions.revert') }}
            </Button>
          </span>
        </div>
        <ul v-if="v.changes.length" class="space-y-0.5 text-2xs">
          <li v-for="c in v.changes" :key="c.kind">
            <span class="font-mono">{{ changeText(c) }}</span>
            <span v-if="c.basis || c.cost" class="text-muted-foreground"> · {{ basisText(c) }}</span>
          </li>
        </ul>
        <p v-else class="text-2xs text-muted-foreground">{{ t('routing.versions.noChanges') }}</p>
      </li>
    </ul>

    <Modal :open="!!viewing" size="lg" scroll-body :title="viewing ? t('routing.versions.textTitle', { n: viewing.version }) : ''" @close="viewing = null">
      <pre class="whitespace-pre-wrap break-words p-4 font-mono text-2xs leading-relaxed">{{ viewing?.text }}</pre>
    </Modal>
  </Card>
</template>
