<script setup lang="ts">
// Activity tab of a server's detail: the commands agents ran on it through `vps_run`
// (sidecar-mcp lib/vps-log.mjs writes them, redacted, kept 30 days), newest first, a page
// at a time. Read fresh whenever the server changes or the tab opens.
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowUpRight, Check, SquareTerminal, X } from 'lucide-vue-next'
import { Banner, Button, EmptyState, Spinner } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { formatDateTime, formatDateTimeFull } from '@/lib/dateFormat'
import { sessionPath } from '@/lib/sidebarNav'
import {
  ACTIVITY_PAGE,
  appendPage,
  commandOutcome,
  formatCommandDuration,
  hasMore,
  projectLabel,
  sessionTarget,
} from '@/lib/serverActivity'
import { backendErrorText } from '@/lib/backendError'
import { useServersStore, type ServerCommand } from '@/stores/servers'

const props = defineProps<{ serverId: string }>()

const { t, locale } = useI18n()
const store = useServersStore()

const rows = ref<ServerCommand[]>([])
const more = ref(false)
const loading = ref(true)
const loadingMore = ref(false)
const error = ref<string | null>(null)
const expanded = ref(new Set<string>())

async function load(id: string) {
  loading.value = true
  error.value = null
  rows.value = []
  more.value = false
  expanded.value = new Set()
  try {
    const page = await store.listCommands(id, { limit: ACTIVITY_PAGE })
    if (id !== props.serverId) return
    rows.value = page
    more.value = hasMore(page)
  } catch (e) {
    if (id === props.serverId) error.value = backendErrorText(e, t)
  } finally {
    if (id === props.serverId) loading.value = false
  }
}

async function loadMore() {
  const id = props.serverId
  const last = rows.value[rows.value.length - 1] as ServerCommand | undefined
  if (!last || loadingMore.value) return
  loadingMore.value = true
  error.value = null
  try {
    const page = await store.listCommands(id, { limit: ACTIVITY_PAGE, before: last.created_at })
    if (id !== props.serverId) return
    rows.value = appendPage(rows.value, page)
    more.value = hasMore(page)
  } catch (e) {
    // The rows already shown stay; the banner says the next page failed.
    if (id === props.serverId) error.value = backendErrorText(e, t)
  } finally {
    loadingMore.value = false
  }
}

watch(() => props.serverId, load, { immediate: true })

function toggle(id: string) {
  const next = new Set(expanded.value)
  if (!next.delete(id)) next.add(id)
  expanded.value = next
}

function sessionLink(row: ServerCommand): string | null {
  const target = sessionTarget(row)
  return target ? sessionPath(target) : null
}

/** The ✓ / ✗ mark, what it shows, and the words a screen reader gets. */
function outcome(row: ServerCommand) {
  const kind = commandOutcome(row)
  if (kind === 'noExit') return { kind, text: t('servers.activity.noExit'), label: t('servers.activity.noExit') }
  const code = row.exit_code ?? 0
  const label = t(kind === 'ok' ? 'servers.activity.ok' : 'servers.activity.failed', { code })
  return { kind, text: String(code), label }
}
</script>

<template>
  <DetailSection :title="t('servers.activity.title')" :hint="t('servers.activity.bashNote')" hint-visible>
    <Banner v-if="error" tone="destructive">{{ t('servers.activity.loadFailed', { error }) }}</Banner>
    <div v-if="loading" class="flex justify-center py-6">
      <Spinner tone="muted" />
    </div>
    <EmptyState
      v-else-if="rows.length === 0 && !error"
      :icon="SquareTerminal"
      :title="t('servers.activity.empty')"
    />
    <ul v-else-if="rows.length > 0" class="space-y-1.5">
      <li
        v-for="row in rows"
        :key="row.id"
        class="min-w-0 rounded-md border border-border/60 px-2.5 py-2"
      >
        <div class="flex min-w-0 items-center gap-2 text-2xs text-muted-foreground">
          <time class="shrink-0 tabular-nums" :datetime="row.created_at" :title="formatDateTimeFull(row.created_at)">
            {{ formatDateTime(row.created_at) }}
          </time>
          <span aria-hidden="true">·</span>
          <span class="min-w-0 truncate" :title="projectLabel(row)">{{ projectLabel(row) }}</span>
          <span class="flex-1" />
          <span
            class="inline-flex shrink-0 items-center gap-0.5 tabular-nums"
            :class="outcome(row).kind === 'ok' ? 'text-success' : 'text-destructive'"
          >
            <component :is="outcome(row).kind === 'ok' ? Check : X" class="h-3 w-3" aria-hidden="true" />
            <span aria-hidden="true">{{ outcome(row).text }}</span>
            <span class="sr-only">{{ outcome(row).label }}</span>
          </span>
          <span class="shrink-0 tabular-nums">{{ formatCommandDuration(row.duration_ms, locale) }}</span>
          <RouterLink
            v-if="sessionLink(row)"
            :to="sessionLink(row)!"
            class="inline-flex shrink-0 items-center gap-0.5 rounded text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            {{ t('servers.activity.openSession') }}
            <ArrowUpRight class="h-3 w-3" aria-hidden="true" />
          </RouterLink>
        </div>
        <button
          type="button"
          class="mt-1 block w-full min-w-0 cursor-pointer rounded text-left font-mono text-xs text-foreground hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :class="expanded.has(row.id) ? 'whitespace-pre-wrap break-all' : 'truncate'"
          :aria-expanded="expanded.has(row.id)"
          :title="expanded.has(row.id) ? t('servers.activity.collapse') : t('servers.activity.expand')"
          @click="toggle(row.id)"
        >{{ row.command }}</button>
        <details v-if="row.output_tail" class="mt-1">
          <summary class="cursor-pointer select-none rounded text-2xs text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
            {{ t('servers.activity.output') }}
          </summary>
          <pre class="mt-1 max-h-60 overflow-auto whitespace-pre-wrap break-all rounded bg-muted px-2 py-1.5 font-mono text-2xs text-foreground">{{ row.output_tail }}</pre>
        </details>
      </li>
    </ul>
    <Button v-if="more && !loading" variant="outline" size="xs" :disabled="loadingMore" @click="loadMore">
      <Spinner v-if="loadingMore" size="xs" />
      {{ t('servers.activity.loadMore') }}
    </Button>
  </DetailSection>
</template>
