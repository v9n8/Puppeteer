<script setup lang="ts">
// MCP servers Puppeteer does not manage, blocked in this session: the engine
// asked for a tool of one, or still started one, and the sidecar denied it
// (backend `run:mcp_blocked`). Shown whatever the run status, until dismissed,
// so the user learns why a tool they expected did not work. Below them, the
// servers Puppeteer meant to pass but left out at start (`skipped`). Each blocked
// server leads to its fix (MX-05): one Puppeteer manages under the same name but
// the project has off is switched on for the project here (from the next
// session); one off app-wide says to turn it on in Settings; any other opens
// Settings › Connections › MCP › Suggestions on it. Server names are another
// tool's config text: rendered as text only.
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { ArrowRight, X } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { blockedFix, skipReasonKey, type BlockedFix, type McpBlockedEntry } from '@/lib/mcpBlocked'
import { settingsLocation } from '@/lib/settingsSections'
import { logNavError } from '@/lib/globalErrors'
import { useMcpServersStore, type ProjectMcpServer } from '@/stores/mcpServers'
import { useRunMcpBlockedStore } from '@/stores/runMcpBlocked'

const props = defineProps<{ runId: string | null; projectId: string | null }>()
const { t } = useI18n()
const router = useRouter()
const { toastError } = useFeatureErrorToast()
const store = useRunMcpBlockedStore()
const mcpStore = useMcpServersStore()
// A session opened after its run ended (or after a reload) has no live listener.
watch(() => props.runId, (id) => { if (id) store.readSkipped(id) }, { immediate: true })
const entries = computed(() => store.blockedOf(props.runId))
const blocked = computed(() => entries.value.filter((e) => !e.skipped))
const skipped = computed(() => entries.value.filter((e) => e.skipped))
// An older Claude CLI gives no provenance: every MCP tool is blocked, ours too.
const noProvenance = computed(() => blocked.value.some((e) => e.noProvenance))

/** The project's servers and their switches, read while something is blocked. */
const projectServers = ref<ProjectMcpServer[]>([])
const enabling = ref<string | null>(null)

async function loadProjectServers() {
  const id = props.projectId
  if (!id || !blocked.value.length) return
  try {
    const servers = await mcpStore.listForProject(id)
    if (id === props.projectId) projectServers.value = servers
  } catch (e) {
    console.warn('[RunMcpBlockedNotice] could not read the project\'s MCP servers', e)
  }
}
watch(() => [props.projectId, blocked.value.length, mcpStore.revision], () => void loadProjectServers(), { immediate: true })

/** Why a server was left out at start; null from an app that sent no reason. */
function skipReasonText(entry: McpBlockedEntry): string | null {
  const key = skipReasonKey(entry)
  return key ? t(key, { detail: entry.detail ?? '' }) : null
}

function fixOf(entry: McpBlockedEntry): BlockedFix {
  return blockedFix(entry, projectServers.value)
}

/** The managed server this project can switch on for a blocked entry, if any. */
function enableTarget(entry: McpBlockedEntry): string | null {
  const fix = fixOf(entry)
  return fix?.kind === 'enable' && props.projectId ? fix.serverId : null
}

/** The project's list plus this server (the backend saves the whole list). */
async function enableForProject(serverId: string) {
  if (!props.projectId || !serverId) return
  enabling.value = serverId
  try {
    const ids = projectServers.value.filter((s) => s.enabled_for_project).map((s) => s.id)
    await mcpStore.setForProject(props.projectId, [...ids, serverId])
    await loadProjectServers()
  } catch (e) {
    toastError(e, { summary: t('errors.mcp.enableFailed') })
  } finally {
    enabling.value = null
  }
}

function openSuggestion(server: string) {
  router.push(settingsLocation({ section: 'mcp' }, { tab: 'suggested', server })).catch((err) => logNavError('mcpBlocked.openSuggestion', err))
}
</script>

<template>
  <Banner v-if="runId && entries.length" tone="warning" class="mb-2" data-run-mcp-blocked>
    <template v-if="blocked.length">
      <p>{{ t('run.mcpBlockedTitle') }}</p>
      <ul class="mt-0.5 space-y-0.5">
        <li v-for="b in blocked" :key="`${b.source}:${b.server}`" class="flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
          <span class="font-mono">{{ b.server }}</span>
          <span class="text-muted-foreground">
            · {{ t('run.mcpBlockedSource', { source: b.source }) }}<template v-if="b.calls">
              · {{ t('run.mcpBlockedCalls', { count: b.calls }) }}</template>
          </span>
          <Button
            v-if="enableTarget(b)"
            variant="outline"
            size="xs"
            :disabled="enabling !== null"
            @click="enableForProject(enableTarget(b) ?? '')"
          >{{ t('run.mcpBlockedEnable') }}</Button>
          <span v-else-if="fixOf(b)?.kind === 'app_off'" class="text-muted-foreground">· {{ t('run.mcpBlockedAppOff') }}</span>
          <span v-else-if="fixOf(b)?.kind === 'next_session'" class="text-success">· {{ t('run.mcpBlockedNextSession') }}</span>
          <Button v-else-if="!fixOf(b)" variant="ghost" size="xs" @click="openSuggestion(b.server)">
            {{ t('run.mcpBlockedOpenSuggestions') }}
            <ArrowRight class="h-3 w-3" />
          </Button>
        </li>
      </ul>
      <p class="mt-0.5 text-muted-foreground">{{ t('run.mcpBlockedHint') }}</p>
      <p v-if="noProvenance" class="mt-0.5">{{ t('run.mcpNoProvenanceHint') }}</p>
    </template>
    <template v-if="skipped.length">
      <p :class="{ 'mt-1': blocked.length }">{{ t('run.mcpSkippedTitle') }}</p>
      <ul class="mt-0.5 space-y-0.5">
        <li v-for="b in skipped" :key="`${b.source}:${b.server}`">
          <span class="font-mono">{{ b.server }}</span>
          <span v-if="skipReasonText(b)" class="text-muted-foreground"> · {{ skipReasonText(b) }}</span>
        </li>
      </ul>
      <p class="mt-0.5 text-muted-foreground">{{ t('run.mcpSkippedHint') }}</p>
    </template>
    <template #actions>
      <button
        type="button"
        class="h-5 w-5 shrink-0 rounded flex items-center justify-center hover:bg-foreground/10 cursor-pointer"
        :title="t('run.mcpBlockedDismiss')"
        :aria-label="t('run.mcpBlockedDismiss')"
        @click="runId && store.dismiss(runId)"
      >
        <X class="h-3 w-3" />
      </button>
    </template>
  </Banner>
</template>
