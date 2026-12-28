<script setup lang="ts">
// Settings → Channels, one Slack source: the MCP server lending the token, the
// projects that switched it on, and whether the token can read DM threads
// (`check_slack_dm_scopes`, the same check as the MCP server's detail). The token
// itself is managed in Settings › MCP, which "Open MCP server" hands over to.
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertCircle, AlertTriangle, CheckCircle2, Server, XCircle } from 'lucide-vue-next'
import { Button, Spinner } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { backendErrorText } from '@/lib/backendError'
import { projectsLine, type ChannelSourceLike } from '@/lib/channelTypes'
import type { SettingsPlace } from '@/lib/settingsSections'

/** One token's answer — mirrors the Rust `DmScopeResult` (never the token). */
interface DmScopeResult {
  serverId: string
  status: 'ok' | 'missing' | 'unknown' | 'token_error'
  missing: string[]
}

const props = defineProps<{ source: ChannelSourceLike }>()
const emit = defineEmits<{ 'open-place': [place: SettingsPlace] }>()

const { t } = useI18n()

const STATUS_ICON = { ok: CheckCircle2, missing: AlertTriangle, unknown: AlertCircle, token_error: XCircle } as const
const STATUS_TONE = {
  ok: 'text-success',
  missing: 'text-warning',
  unknown: 'text-muted-foreground',
  token_error: 'text-destructive',
} as const

// Starts true when a check will run, so the fallback line never flashes first.
const checking = ref(props.source.enabled && props.source.hasToken)
const dm = ref<DmScopeResult | null>(null)
const checkError = ref<string | null>(null)

const projectsText = computed(() => {
  const line = projectsLine({ projects: props.source.projects.map((p) => p.name), allProjects: props.source.allProjects })
  return 'list' in line ? t(line.key, { list: line.list }) : t(line.key)
})

// The check only covers servers on app-wide with a token: no call for the others.
onMounted(async () => {
  if (!props.source.enabled || !props.source.hasToken) return
  checking.value = true
  try {
    const all = await invoke<DmScopeResult[]>('check_slack_dm_scopes')
    dm.value = all.find((r) => r.serverId === props.source.serverId) ?? null
  } catch (e) {
    checkError.value = t('mcp.slackDm.checkFailed', { error: backendErrorText(e, t) })
  } finally {
    checking.value = false
  }
})

const dmText = computed(() => {
  const r = dm.value
  if (!r) return ''
  return r.status === 'missing'
    ? t('mcp.slackDm.status.missing', { scopes: r.missing.join(', ') })
    : t(`mcp.slackDm.status.${r.status}`)
})
</script>

<template>
  <div class="space-y-3 text-xs">
    <p>{{ t('channels.slack.source', { name: source.serverName }) }}</p>
    <p class="text-muted-foreground">{{ projectsText }}</p>
    <div class="space-y-1">
      <div class="font-medium">{{ t('mcp.slackDm.title') }}</div>
      <p v-if="!source.enabled" class="text-2xs text-warning">{{ t('channels.slack.off') }}</p>
      <p v-else-if="!source.hasToken" class="text-2xs text-warning">{{ t('channels.slack.noToken') }}</p>
      <p v-else-if="checking" class="flex items-center gap-1.5 text-2xs text-muted-foreground">
        <Spinner size="xs" />
        {{ t('mcp.slackDm.checking') }}
      </p>
      <p v-else-if="checkError" class="text-2xs text-destructive">{{ checkError }}</p>
      <p v-else-if="dm" class="flex items-start gap-1.5 text-2xs">
        <component :is="STATUS_ICON[dm.status]" class="mt-px h-3 w-3 shrink-0" :class="STATUS_TONE[dm.status]" />
        <span class="text-muted-foreground">{{ dmText }}</span>
      </p>
      <!-- The check returned nothing for this server (e.g. switched off meanwhile). -->
      <p v-else class="text-2xs text-muted-foreground">{{ t('mcp.slackDm.status.unknown') }}</p>
    </div>
    <div class="flex justify-end">
      <Button size="xs" variant="outline" @click="emit('open-place', { section: 'mcp', mcpServerId: source.serverId })">
        <Server class="h-3 w-3" />
        {{ t('channels.slack.openMcp') }}
      </Button>
    </div>
  </div>
</template>
