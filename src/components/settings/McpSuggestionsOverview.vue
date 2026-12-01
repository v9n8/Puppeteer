<script setup lang="ts">
// Right pane of Settings › Connections › MCP › Suggestions while no row is open:
// what the tab holds, and (local only) the scan of servers set up outside
// Puppeteer — how many runs block, when it was read, a Reload, and the sources
// or claude.ai connector checks that failed (their rows cannot show them).
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, RefreshCw } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import { clockText } from '@/lib/projectHealth'
import { splitRows } from '@/lib/mcpDiscovery'
import { useMcpDiscoveryStore } from '@/stores/mcpDiscovery'

const props = defineProps<{
  /** False in remote mode: no scan of this machine. */
  canDiscover: boolean
}>()

const { t } = useI18n()
const store = useMcpDiscoveryStore()

const view = computed(() => (props.canDiscover ? store.viewOf(null) : null))
const loading = computed(() => store.loading[''] ?? false)
const error = computed(() => (props.canDiscover ? store.errors[''] ?? null : null))

const meta = computed(() => {
  const v = view.value
  if (!v) return ''
  const parts = [t('mcp.discovery.blockedCount', { count: v.blockedCount })]
  const at = v.scannedAt ? Date.parse(v.scannedAt) : NaN
  if (!Number.isNaN(at)) parts.push(t('mcp.discovery.readAt', { time: clockText(at) }))
  if (v.probing) parts.push(t('mcp.discovery.probing'))
  return parts.join(' · ')
})

/** Unreadable sources, then failed connector checks (one line per Claude profile). */
const problems = computed(() => {
  const v = view.value
  if (!v) return []
  // Settings' view also holds every project's unreadable files: each names its file.
  const split = splitRows(v.global, v.profiles, v.problems)
  return [
    ...split.problems.map((p) => ({ key: `${p.source}|${p.label}`, text: `${p.source} · ${t('mcp.discovery.sourceProblem', { label: p.label, message: p.message })}` })),
    ...split.connectors.flatMap((g) =>
      g.problems.map((p) => ({
        key: `S1|${g.profile.ref}|${p.message}`,
        text: `${t('mcp.discovery.connectorGroup', { profile: g.profile.label ?? t('mcp.discovery.globalProfile') })} · ${t('mcp.discovery.probeFailed', { message: p.message })}`,
      })),
    ),
  ]
})
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col">
    <DetailHeader :title="t('mcp.suggestions.title')">
      <template v-if="canDiscover" #meta>
        <span :title="t('mcp.discovery.blockedTitle')">{{ meta }}</span>
      </template>
      <template v-if="canDiscover" #actions>
        <Button
          variant="outline"
          size="sm"
          :disabled="loading"
          :title="t('mcp.discovery.reloadTitle')"
          @click="store.reload(null)"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': loading || view?.probing }" />
          {{ t('mcp.discovery.reload') }}
        </Button>
      </template>
    </DetailHeader>

    <div class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
      <div class="max-w-2xl space-y-3">
        <p class="text-xs leading-relaxed text-muted-foreground">{{ t('mcp.suggestions.hint') }}</p>
        <p v-if="canDiscover" class="text-xs leading-relaxed text-muted-foreground">{{ t('mcp.discovery.globalHint') }}</p>
        <Banner v-if="error" tone="destructive">{{ t('mcp.discovery.loadFailed', { error }) }}</Banner>
        <p
          v-for="p in problems"
          :key="p.key"
          class="flex items-start gap-1.5 text-2xs text-destructive"
        >
          <AlertTriangle class="mt-px h-3 w-3 shrink-0" />
          <span class="min-w-0 break-words">{{ p.text }}</span>
        </p>
        <p class="pt-2 text-xs text-muted-foreground/70">{{ t('mcp.suggestions.noSelection') }}</p>
      </div>
    </div>
  </section>
</template>
