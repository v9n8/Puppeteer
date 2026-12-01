<script setup lang="ts">
// Right pane of Settings › Connections › MCP › Suggestions for a server found
// outside Puppeteer: where it is set up, how it launches, its env / header key
// names (never a VALUE), conflicts, and what can be done — "Import into
// Puppeteer" behind a confirm that shows the command or URL, Sync / Open for a
// copy whose source changed, or why nothing can be done (blocked, unreadable).
// Names and fields are untrusted text from other tools' files: rendered as text only.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowRight, Download, RefreshCw } from 'lucide-vue-next'
import { Badge, Button } from '@/components/ui'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { errorText } from '@/lib/featureGate'
import { conflictTone, rowAction, type ClaudeProfile, type ConflictCode, type DiscoveryRow } from '@/lib/mcpDiscovery'
import { serverLine } from '@/lib/mcpRows'
import { useMcpDiscoveryStore } from '@/stores/mcpDiscovery'
import { useMcpServersStore } from '@/stores/mcpServers'

const props = defineProps<{
  row: DiscoveryRow
  profiles: ClaudeProfile[]
  /** A project's own source: the project's name; '' for a global one. */
  projectName: string
}>()

const emit = defineEmits<{
  /** Open the managed copy. */
  open: [serverId: string]
  /** Imported (or already managed): the copy's id. */
  imported: [serverId: string]
}>()

const { t, te } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const store = useMcpDiscoveryStore()
const servers = useMcpServersStore()

const action = computed(() => rowAction(props.row))
const isStdio = computed(() => props.row.summary?.transport === 'stdio')
const launchLine = computed(() => {
  const s = props.row.summary
  if (!s) return ''
  return serverLine({ transport: isStdio.value ? 'stdio' : 'http', command: s.command, args: s.args, url: s.url })
})
const profileName = computed(() => (props.row.profile ? props.row.profile.label ?? t('mcp.discovery.globalProfile') : ''))
const transportText = computed(() =>
  props.row.transport === 'connector' || props.row.transport === 'unknown'
    ? t(`mcp.discovery.transport.${props.row.transport}`)
    : props.row.transport,
)
const appName = computed(() => {
  const app = props.row.app
  if (!app) return ''
  return te(`configImport.adapter.${app}`) ? t(`configImport.adapter.${app}`) : app
})

function conflictTitle(code: ConflictCode): string {
  if (code === 'C3') return t('mcp.discovery.conflictTitle.C3', { key: props.row.importName })
  const others = props.profiles.find((p) => p.ref === props.row.profile?.ref)?.sameLoginAs ?? []
  const name = (ref: string) => {
    const p = props.profiles.find((x) => x.ref === ref)
    return p ? p.label ?? t('mcp.discovery.globalProfile') : ref
  }
  return t(`mcp.discovery.conflictTitle.${code}`, { others: others.map(name).join(', ') })
}

/** The confirm shows what will run (or the URL it will call) before anything is copied. */
function confirmText(): string {
  const what = props.row.source === 'S1'
    ? t('mcp.suggestions.importConfirm.connector', { profile: profileName.value })
    : t(isStdio.value ? 'mcp.suggestions.importConfirm.command' : 'mcp.suggestions.importConfirm.url', { line: launchLine.value })
  return `${what}\n\n${t('mcp.suggestions.importConfirm.body')}`
}

async function importRow() {
  const ok = await confirm({
    title: t('mcp.suggestions.importConfirm.title', { name: props.row.name }),
    message: confirmText(),
    confirmLabel: t('mcp.suggestions.importConfirm.confirm'),
    variant: 'primary',
  })
  if (!ok) return
  try {
    const [outcome] = await store.importRows([props.row.id])
    if (!outcome || outcome.status === 'failed') {
      toast.error(outcome?.message ?? t('configImport.outcome.failed'))
      return
    }
    const copy = servers.items.find((s) => s.name === outcome.name)
    if (copy) emit('imported', copy.id)
  } catch (e) {
    // Local-only: a remote desktop gets `remote_denied_local_only`.
    toast.error(errorText(e, t))
  }
}

async function syncRow() {
  if (!props.row.serverId) return
  try {
    const server = await store.sync(props.row.serverId)
    toast.success(t('mcp.discovery.synced', { name: server.name }))
  } catch (e) {
    toast.error(errorText(e, t))
  }
}
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col">
    <DetailHeader :title="row.name">
      <template #meta>{{ row.source }} · {{ t(`mcp.discovery.source.${row.source}`) }} · {{ t(`mcp.discovery.state.${row.state}`) }}</template>
      <template #actions>
        <Button v-if="action === 'import'" size="sm" :disabled="store.busy.has(row.id)" @click="importRow">
          <Download class="h-3.5 w-3.5" />
          {{ store.busy.has(row.id) ? t('mcp.list.importing') : t('mcp.suggestions.import') }}
        </Button>
        <template v-else-if="action === 'sync' && row.serverId">
          <Button size="sm" :disabled="store.busy.has(row.serverId)" @click="syncRow">
            <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': store.busy.has(row.serverId) }" />
            {{ store.busy.has(row.serverId) ? t('mcp.discovery.syncing') : t('mcp.discovery.sync') }}
          </Button>
          <Button variant="ghost" size="sm" :title="t('mcp.discovery.openTitle')" @click="emit('open', row.serverId)">
            {{ t('mcp.discovery.open') }}
            <ArrowRight class="h-3.5 w-3.5" />
          </Button>
        </template>
      </template>
    </DetailHeader>

    <div class="min-h-0 flex-1 overflow-y-auto px-5">
      <div class="max-w-xl">
        <p v-if="action === 'sync'" class="pt-4 text-xs text-warning">{{ t('mcp.discovery.changedNotice') }}</p>
        <p v-else-if="action === 'problem'" class="break-words pt-4 text-xs text-destructive">
          {{ t('mcp.discovery.problemLine', { message: row.problem ?? '' }) }}
        </p>
        <p v-else-if="action === 'blocked'" class="pt-4 text-xs text-muted-foreground">{{ t('mcp.discovery.blockedNotice') }}</p>

        <DetailSection :title="t('mcp.detail.about')">
          <dl class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-xs leading-relaxed">
            <dt class="text-muted-foreground">{{ t('mcp.detail.source') }}</dt>
            <dd class="min-w-0 break-words">{{ t(`mcp.discovery.source.${row.source}`) }}<template v-if="appName"> · {{ appName }}</template></dd>
            <dt class="text-muted-foreground">{{ t('mcp.editor.transport') }}</dt>
            <dd>{{ transportText }}<template v-if="row.engineStatus"> · {{ row.engineStatus }}</template></dd>
            <template v-if="projectName">
              <dt class="text-muted-foreground">{{ t('mcp.suggestions.project') }}</dt>
              <dd class="min-w-0 break-words">{{ projectName }}</dd>
            </template>
            <template v-if="row.source !== 'S1'">
              <dt class="text-muted-foreground">{{ t('mcp.suggestions.file') }}</dt>
              <dd class="min-w-0 break-all font-mono">{{ row.originLabel }}</dd>
            </template>
            <template v-if="row.profile">
              <dt class="text-muted-foreground">{{ t('mcp.suggestions.profile') }}</dt>
              <dd>{{ profileName }}</dd>
            </template>
          </dl>
        </DetailSection>

        <DetailSection v-if="launchLine" :title="isStdio ? t('mcp.detail.command') : t('mcp.editor.url')">
          <code class="block break-all rounded-md bg-muted/60 px-2.5 py-1.5 font-mono text-xs">{{ launchLine }}</code>
        </DetailSection>

        <DetailSection v-if="row.summary" :title="isStdio ? t('mcp.suggestions.envKeys') : t('mcp.suggestions.headerKeys')" :hint="t('mcp.suggestions.keysHint')">
          <div v-if="(isStdio ? row.summary.env_keys : row.summary.header_keys).length" class="flex flex-wrap gap-1">
            <Badge v-for="key in isStdio ? row.summary.env_keys : row.summary.header_keys" :key="key" tone="neutral" size="sm" class="font-mono">{{ key }}</Badge>
          </div>
          <p v-else class="text-2xs text-muted-foreground">{{ t('mcp.suggestions.noKeys') }}</p>
        </DetailSection>

        <DetailSection v-if="row.conflicts.length" :title="t('mcp.suggestions.conflicts')">
          <div class="flex flex-wrap gap-1">
            <Badge v-for="code in row.conflicts" :key="code" :tone="conflictTone(code)" size="sm" :title="conflictTitle(code)">
              {{ t(`mcp.discovery.conflict.${code}`) }}
            </Badge>
          </div>
        </DetailSection>
      </div>
    </div>
  </section>
</template>
