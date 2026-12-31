<script setup lang="ts">
// Settings → "Features": one switch per module; clicking a module lists its
// props. A locked, module-off or degraded prop carries an icon after its name
// whose tooltip gives the reason (a prop missing a dependency says what it
// lacks), and "Restore defaults" first lists what it would turn off
// (a `reset_features` dry run). A switch listed in `CONFIRM_ON` asks before it
// goes on. A `?feature=` link (`reveal`) opens the groups of the switches it
// names and lights their rows. A module locked off for this release shows why
// next to its locked switch.
import { computed, nextTick, ref, useId, watch, type Component } from 'vue'
import { useI18n } from 'vue-i18n'
import { Ban, ChevronRight, Lock, PowerOff, RotateCcw, ToggleRight, TriangleAlert } from 'lucide-vue-next'
import SettingsSectionHead from '@/components/settings/SettingsSectionHead.vue'
import { revealSettingsRows } from '@/components/settings/revealSettingsRow'
import { Badge, Banner, BetaBadge, Button, Card, InfoTip, Skeleton, Spinner, ToggleSwitch } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { invoke } from '@/lib/tauri'
import {
  CMD_RESET_FEATURES,
  CMD_SET_FEATURE,
  confirmOnKey,
  featureRows,
  type FeatureReasonKey,
  type FeatureTree,
  type PropRow,
} from '@/lib/featureGate'
import { featureRowId, featuresToReveal } from '@/lib/featureHint'
import { useFeaturesStore } from '@/stores/features'

const props = defineProps<{
  /** Switch ids of the link (`place.features`); named `reveal`, `features` is the store below. */
  reveal?: string[]
}>()

const { t } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const features = useFeaturesStore()

const rows = computed(() => featureRows(features.tree))
const expanded = ref(new Set<string>())
// The Remote row's Beta badge sits inside the expand button: it describes the button,
// with the one-line description under the name.
const remoteBetaDescId = useId()
const remoteDescId = useId()
/** Id being written, or `reset`. */
const busy = ref<string | null>(null)

// Waits for the tree (a fresh window may not have it yet). Groups are only ever
// added, so a second link keeps what the first one opened.
watch(
  [() => props.reveal?.join(',') ?? '', () => features.loaded],
  async ([key, loaded]) => {
    if (!key || !loaded) return
    const { expand, rows: hits } = featuresToReveal(features.tree, props.reveal ?? [])
    if (!hits.length) return
    expanded.value = new Set([...expanded.value, ...expand])
    await nextTick()
    revealSettingsRows(hits)
  },
  { immediate: true },
)

function toggleExpanded(module: string) {
  const next = new Set(expanded.value)
  if (!next.delete(module)) next.add(module)
  expanded.value = next
}

const REASON_ICONS: Record<FeatureReasonKey, Component> = {
  'features.reason.locked': Lock,
  'features.reason.module_off': PowerOff,
  'features.reason.missing_dependency': TriangleAlert,
  'features.reason.unavailable': Ban,
}

/** Display name of a module or prop id. */
function nameOf(id: string): string {
  return features.tree.some((m) => m.module === id) ? t(`features.module.${id}`) : t(`features.prop.${id}`)
}

/** Why a prop is locked, off with its module or degraded; empty for none. */
function reasonText(p: PropRow): string {
  return p.reasonKey ? t(p.reasonKey, { deps: p.degraded.map(nameOf).join(', ') }) : ''
}

async function setFeature(id: string, enabled: boolean) {
  if (busy.value) return
  busy.value = id
  try {
    const ask = confirmOnKey(id, enabled)
    if (ask && !(await confirm({ title: t(`${ask}.title`), message: t(`${ask}.message`), confirmLabel: t(`${ask}.confirm`) }))) {
      return
    }
    features.tree = await invoke<FeatureTree>(CMD_SET_FEATURE, { id, enabled })
  } catch (e) {
    toastError(e, { summary: t('features.settings.saveFailed') })
  } finally {
    busy.value = null
  }
}

async function resetDefaults() {
  if (busy.value) return
  busy.value = 'reset'
  try {
    const off = await invoke<string[]>(CMD_RESET_FEATURES, { dryRun: true })
    const ok = await confirm({
      title: t('features.settings.resetTitle'),
      message: off.length
        ? t('features.settings.resetMessage', { list: off.map((id) => `• ${nameOf(id)}`).join('\n') })
        : t('features.settings.resetNothingOff'),
      confirmLabel: t('features.settings.reset'),
    })
    if (!ok) return
    await invoke<string[]>(CMD_RESET_FEATURES, { dryRun: false })
    await features.refresh()
    toast.success(t('features.settings.resetDone'))
  } catch (e) {
    toastError(e, { summary: t('features.settings.resetFailed') })
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <div class="space-y-4">
  <SettingsSectionHead :title="t('features.settings.title')" :intro="t('features.settings.help')" />
  <Card body-class="p-4 space-y-4" data-settings-id="features-modules">
    <template #header>
      <ToggleRight class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('features.settings.title') }}</span>
      <Button
        variant="outline"
        size="xs"
        class="ml-auto"
        :disabled="busy !== null || !rows.length"
        @click="resetDefaults"
      >
        <Spinner v-if="busy === 'reset'" size="xs" />
        <RotateCcw v-else class="h-3 w-3" />
        {{ t('features.settings.reset') }}
      </Button>
    </template>

    <Skeleton v-if="!features.loaded" class="h-24" />

    <Banner v-else-if="!rows.length" tone="destructive" live>
      {{ t('features.settings.loadError', { error: features.error ?? '' }) }}
    </Banner>

    <div v-else class="divide-y divide-border/60 overflow-hidden rounded-lg border border-border/60">
      <div v-for="m in rows" :key="m.module">
        <div
          class="flex items-center gap-3 px-3.5"
          :class="[expanded.has(m.module) && 'bg-muted/40', m.module === 'remote' ? 'pb-1 pt-2.5' : 'py-2.5']"
          :data-settings-id="featureRowId(m.module)"
        >
          <button
            type="button"
            class="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
            :aria-expanded="expanded.has(m.module)"
            :aria-describedby="m.module === 'remote' ? `${remoteBetaDescId} ${remoteDescId}` : undefined"
            @click="toggleExpanded(m.module)"
          >
            <ChevronRight
              class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
              :class="expanded.has(m.module) && 'rotate-90'"
            />
            <span class="truncate text-sm font-medium text-foreground">{{ t(`features.module.${m.module}`) }}</span>
            <Badge v-if="m.locked" tone="neutral" size="xs" class="shrink-0">{{ t('features.settings.core') }}</Badge>
            <!-- Beta: every prop of `remote` goes through a relay the user hosts. -->
            <BetaBadge
              v-if="m.module === 'remote'"
              :tip="t('settings.devicesBeta.notice')"
              :desc-id="remoteBetaDescId"
            />
            <span class="ml-auto shrink-0 text-2xs tabular-nums text-muted-foreground">
              {{ t('features.settings.onCount', { on: m.onCount, total: m.props.length }) }}
            </span>
            <span v-if="m.unavailable" class="shrink-0 text-2xs text-muted-foreground">
              {{ t('features.reason.unavailable') }}
            </span>
          </button>
          <ToggleSwitch
            size="md"
            :checked="m.checked"
            :disabled="!m.editable || (busy !== null && busy !== m.module)"
            :loading="busy === m.module"
            :label="t(`features.module.${m.module}`)"
            @toggle="setFeature(m.module, !m.checked)"
          />
        </div>
        <!-- Aligned with the name: px-3.5 + chevron + gap-2. -->
        <p
          v-if="m.module === 'remote'"
          :id="remoteDescId"
          class="pb-2.5 pl-9 pr-3.5 text-2xs text-muted-foreground"
          :class="expanded.has(m.module) && 'bg-muted/40'"
        >
          {{ t('features.desc.remote') }}
        </p>

        <!-- Tree lines: the trunk sits under the header's chevron (px-3.5 + half its
             width = 21px); the last row stops it halfway (└). -->
        <ul v-if="expanded.has(m.module)" class="border-t border-border/40 bg-muted/20">
          <li
            v-for="p in m.props"
            :key="p.id"
            :data-settings-id="featureRowId(p.id)"
            class="relative flex items-center gap-3 py-2 pl-9 pr-3.5 transition-colors hover:bg-accent/50 before:absolute before:inset-y-0 before:left-[21px] before:w-px before:bg-muted-foreground/40 last:before:bottom-1/2 after:absolute after:left-[21px] after:top-1/2 after:h-px after:w-2.5 after:bg-muted-foreground/40"
          >
            <div class="flex min-w-0 flex-1 items-center gap-1.5" :class="p.muted && 'opacity-60'">
              <span class="min-w-0 text-xs text-foreground">{{ t(`features.prop.${p.id}`) }}</span>
              <InfoTip v-if="p.reasonKey" :text="reasonText(p)">
                <template #trigger>
                  <span
                    tabindex="0"
                    role="img"
                    :aria-label="reasonText(p)"
                    class="inline-flex cursor-help rounded-sm focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
                    :class="p.reasonKey === 'features.reason.missing_dependency' ? 'text-warning' : 'text-muted-foreground'"
                  >
                    <component :is="REASON_ICONS[p.reasonKey]" class="h-3.5 w-3.5" />
                  </span>
                </template>
              </InfoTip>
            </div>
            <ToggleSwitch
              :checked="p.checked"
              :disabled="!p.editable || (busy !== null && busy !== p.id)"
              :loading="busy === p.id"
              :label="t(`features.prop.${p.id}`)"
              @toggle="setFeature(p.id, !p.checked)"
            />
          </li>
        </ul>
      </div>
    </div>
  </Card>
  </div>
</template>
