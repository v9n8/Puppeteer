<script setup lang="ts">
// The state behind a model select: still loading, no signed-in source, a scan
// running, failed or empty (with a way to scan again), or a saved model the scan
// no longer lists and the one new sessions use instead. Shows nothing when the
// list is ready and the saved model is in it.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { RouterLink } from 'vue-router'
import { RotateCw } from 'lucide-vue-next'
import { Button, Spinner } from '@/components/ui'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { unlistedValue, type CatalogEngine } from '@/lib/modelCatalog'

const props = defineProps<{
  engine: CatalogEngine
  /** The saved model of the select, if any. */
  current?: string | null
  projectId?: string | null
  accountId?: string | null
  /** The saved value is passed to runs as saved even when unlisted (fallback, sub-agent):
   * name it as such instead of a replacement. */
  passedAsSaved?: boolean
}>()

const { t } = useI18n()
const catalog = useModelCatalogStore()
const engineName = computed(() => (props.engine === 'codex' ? 'Codex' : 'Claude'))
const status = computed(() => catalog.status(props.engine, props.projectId, props.accountId))
const error = computed(() => catalog.sourceError(props.engine, props.projectId, props.accountId))
const checkError = computed(() => catalog.checkError(props.engine, props.projectId, props.accountId))
const options = computed(() => catalog.offered(props.engine, null, props.projectId, props.accountId))
const unlisted = computed(() => (status.value === 'ready' ? unlistedValue(props.current, options.value) : null))
const replacement = computed(() => {
  const saved = props.current?.trim()
  if (props.passedAsSaved || !saved || status.value !== 'ready') return null
  if (options.value.some((o) => o.value === saved)) return null
  return catalog.defaultModel(props.engine, props.projectId, props.accountId)
})
const canRescan = computed(() =>
  status.value === 'failed' || status.value === 'empty' || (status.value === 'ready' && !!(error.value || checkError.value)))
function rescan() {
  void catalog.rescan(props.engine, catalog.sourceAccount(props.engine, props.projectId, props.accountId))
}
</script>

<template>
  <div v-if="status !== 'ready' || error || checkError || replacement || (passedAsSaved && unlisted)" class="mt-1 space-y-1 text-2xs leading-relaxed" :data-model-source="status">
    <p v-if="status === 'loading'" class="text-muted-foreground" role="status">{{ t('modelSource.loading') }}</p>
    <p v-else-if="status === 'none'" class="text-muted-foreground">
      {{ t('modelSource.none', { engine: engineName }) }}
      <RouterLink to="/settings/engines" class="underline underline-offset-2 hover:text-foreground">{{ t('modelSource.openEngines') }}</RouterLink>
    </p>
    <p v-else-if="status === 'scanning'" class="inline-flex items-center gap-1.5 text-muted-foreground" role="status">
      <Spinner size="sm" />{{ t('modelSource.scanning', { engine: engineName }) }}
    </p>
    <p v-else-if="status === 'failed'" class="text-destructive" role="alert">{{ t('modelSource.failed', { engine: engineName, error }) }}</p>
    <p v-else-if="status === 'empty'" class="text-warning">{{ t('modelSource.empty', { engine: engineName }) }}</p>
    <p v-else-if="checkError" class="text-warning">{{ t('modelSource.unconfirmed', { engine: engineName, error: checkError }) }}</p>
    <p v-else-if="error" class="text-warning">{{ t('modelSource.stale', { error }) }}</p>
    <p v-if="passedAsSaved && unlisted" class="text-warning">{{ t('modelSource.passedAsSaved', { saved: unlisted }) }}</p>
    <p v-if="replacement" class="text-warning">{{ t('modelSource.replaced', { saved: current, model: replacement }) }}</p>
    <Button v-if="canRescan" variant="outline" size="xs" @click="rescan">
      <RotateCw class="h-3.5 w-3.5" />{{ t('modelSource.rescan') }}
    </Button>
  </div>
</template>
