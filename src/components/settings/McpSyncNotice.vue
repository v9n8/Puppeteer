<script setup lang="ts">
// Above a managed server's pane in Settings › Connections › MCP when the source
// it was imported from changed since (MX-06): says so and offers Sync, which
// copies the source again and keeps every switch (app-wide, project, session).
// Off while the pane has unsaved edits: a save after the sync would undo it.
import { useI18n } from 'vue-i18n'
import { RefreshCw } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useMcpDiscoveryStore } from '@/stores/mcpDiscovery'

const props = defineProps<{
  serverId: string
  /** The server's pane has unsaved edits. */
  dirty: boolean
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const store = useMcpDiscoveryStore()

async function sync() {
  try {
    const server = await store.sync(props.serverId)
    toast.success(t('mcp.discovery.synced', { name: server.name }))
  } catch (e) {
    toastError(e, { summary: t('errors.mcp.syncFailed') })
  }
}
</script>

<template>
  <Banner tone="warning" class="mx-5 mt-3 shrink-0">
    {{ t('mcp.discovery.changedNotice') }}
    <template #actions>
      <Button
        size="xs"
        :disabled="dirty || store.busy.has(serverId)"
        :title="dirty ? t('mcp.discovery.syncDirty') : undefined"
        @click="sync"
      >
        <RefreshCw class="h-3 w-3" :class="{ 'animate-spin': store.busy.has(serverId) }" />
        {{ store.busy.has(serverId) ? t('mcp.discovery.syncing') : t('mcp.discovery.sync') }}
      </Button>
    </template>
  </Banner>
</template>
