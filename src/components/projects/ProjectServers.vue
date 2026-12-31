<script setup lang="ts">
// Servers & permissions tab of the project detail column: the VPS deploy
// targets switched on for the project, and its always-allow / always-deny tools.
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CheckCircle2, Rocket, RotateCw, ShieldCheck, Trash2, XCircle } from 'lucide-vue-next'
import { Badge, Banner, Button, Card, CountPill, InfoTip, Skeleton, ToggleSwitch } from '@/components/ui'
import ServerStatusDot from '@/components/servers/ServerStatusDot.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import type { Project } from '@/stores/projects'
import { useServersStore, type ProjectServer, type VpsServer } from '@/stores/servers'
import { useToolPermissionsStore } from '@/stores/toolPermissions'
import { useLiveRunsStore } from '@/stores/liveRuns'
import { useFeaturesStore } from '@/stores/features'
import { parentLock, switchView } from '@/lib/configLock'
import { serverCheckAge, serverDot, serverStaleAge, serverStatus } from '@/lib/serverRows'
import { backendErrorText } from '@/lib/backendError'
import { visibleInterval } from '@/lib/visibleInterval'

const props = defineProps<{ project: Project; section: 'deploy' | 'tools' }>()

const { t } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const serversStore = useServersStore()
const toolPerms = useToolPermissionsStore()
const live = useLiveRunsStore()
const features = useFeaturesStore()

const projectId = computed(() => props.project.id)

// ── Tool permissions (allow/deny always) for this project ──────────────────
const allowTools = computed(() => toolPerms.getAllow(projectId.value))
const denyTools = computed(() => toolPerms.getDeny(projectId.value))
const hasToolPerms = computed(() => allowTools.value.length > 0 || denyTools.value.length > 0)

function revokeTool(tool: string) {
  toolPerms.reset(projectId.value, tool)
  live.syncToolPermissions(projectId.value)
  toast.success(t('projectDetail.toastToolRevoked', { tool }))
}

function flipTool(tool: string, to: 'allow' | 'deny') {
  if (to === 'allow') toolPerms.allow(projectId.value, tool)
  else toolPerms.deny(projectId.value, tool)
  live.syncToolPermissions(projectId.value)
  toast.success(t('projectDetail.toastToolFlipped', { tool, to }))
}

async function resetAllToolPerms() {
  if (!(await confirm({
    title: t('projectDetail.resetToolPermsTitle'),
    message: t('projectDetail.resetToolPermsMessage'),
    confirmLabel: t('projectDetail.resetAll'),
  }))) return
  for (const tool of [...allowTools.value, ...denyTools.value]) toolPerms.reset(projectId.value, tool)
  live.syncToolPermissions(projectId.value)
  toast.success(t('projectDetail.toastToolPermsReset'))
}

// --- Deploy: per-project VPS enable/disable (simple on/off, no roles) ---
const projectServers = ref<ProjectServer[]>([])
const loadingDeploy = ref(false)
const deployError = ref<string | null>(null)
const togglingServerId = ref<string | null>(null)

// Set of VPS ids currently enabled (mapped) for this project.
const enabledServerIds = computed(() => new Set(projectServers.value.map(s => s.id)))
// The VPS feature off locks every switch (the backend refuses to map then); the mappings stay.
const vpsLock = computed(() => parentLock(features.isOn('infra_access.vps')))
const serverView = (server: VpsServer) => switchView(enabledServerIds.value.has(server.id), vpsLock.value)
// A failed read must not look like "no servers" (or like every switch off).
const loadError = computed(() => serversStore.error ?? deployError.value)
// The store's first read counts too, so a slow list does not flash the empty text.
const loading = computed(() => loadingDeploy.value || (serversStore.loading && serversStore.items.length === 0))

// Check ages and stale dots move while the tab stays open; the clock starts no test.
const now = ref(Date.now())
const stopTick = visibleInterval(() => (now.value = Date.now()), 60_000)
onUnmounted(stopTick)

function checkedText(server: VpsServer): string {
  const age = serverCheckAge(server, now.value, t)
  return age !== null ? t('projectDetail.serverRow.checked', { age }) : t('projectDetail.serverRow.neverChecked')
}

/** Reload the project's mappings; `false` when the read failed (the banner shows why). */
async function loadProjectServers(): Promise<boolean> {
  const id = projectId.value
  loadingDeploy.value = true
  deployError.value = null
  try {
    const servers = await serversStore.listForProject(id)
    // A slower answer for a project the user already left is dropped.
    if (id === projectId.value) projectServers.value = servers
    return true
  } catch (e) {
    if (id !== projectId.value) return false
    // The previous list may belong to another project: drop it so no switch shows a wrong state.
    projectServers.value = []
    deployError.value = backendErrorText(e, t)
    return false
  } finally {
    // The current project's own load clears its skeleton, not a late answer for the one left.
    if (id === projectId.value) loadingDeploy.value = false
  }
}

async function retry() {
  await Promise.all([serversStore.fetchServers(), loadProjectServers()])
}

// Toggle a VPS on/off for this project. Enabling maps it with the default role;
// disabling removes every role mapping the server has for the project.
async function handleToggleDeployServer(server: VpsServer) {
  if (togglingServerId.value || vpsLock.value) return
  togglingServerId.value = server.id
  const isEnabled = enabledServerIds.value.has(server.id)
  try {
    if (isEnabled) {
      const mappings = projectServers.value.filter(s => s.id === server.id)
      for (const m of mappings) {
        await serversStore.unmap(projectId.value, m.id, m.role)
      }
    } else {
      await serversStore.mapToProject(projectId.value, server.id, '')
    }
    // The change was saved; a failed reload shows the error banner instead of "Saved".
    if (await loadProjectServers()) toast.success(t('projectDetail.toastSaved'))
  } catch (e) {
    toastError(e, { summary: t('projectDetail.serversFailed') })
  } finally {
    togglingServerId.value = null
  }
}

// fetchServers never rejects: a failure lands in serversStore.error (read by loadError).
void serversStore.fetchServers()
watch(projectId, loadProjectServers, { immediate: true })
</script>

<template>
  <!-- Deploy targets (per-project VPS enable/disable) -->
  <div v-if="section === 'deploy'" class="max-w-lg space-y-5">
    <Card>
      <template #header>
        <Rocket class="h-3.5 w-3.5 text-muted-foreground" />
        <span class="text-xs font-semibold">{{ t('projectDetail.deployTargets') }}</span>
        <CountPill v-if="projectServers.length > 0" size="sm">{{ projectServers.length }}</CountPill>
        <RouterLink to="/servers" class="ml-auto text-2xs text-primary hover:underline">{{ t('projectDetail.manage') }}</RouterLink>
      </template>

      <!-- Loading -->
      <div v-if="loading" class="divide-y divide-border/50">
        <div v-for="i in 2" :key="i" class="flex items-center gap-3 px-4 py-3">
          <div class="flex-1 space-y-1.5">
            <Skeleton class="h-2.5 w-24 rounded" />
            <Skeleton class="h-2 w-36 rounded" />
          </div>
          <Skeleton class="h-6 w-11 shrink-0 rounded-full" />
        </div>
      </div>

      <!-- Read failed: say so instead of showing "no servers" -->
      <Banner v-else-if="loadError" tone="destructive" class="m-3">
        {{ t('projectDetail.serverRow.loadFailed', { error: loadError }) }}
        <template #actions>
          <Button variant="ghost" size="xs" @click="retry">
            <RotateCw class="h-3 w-3" />
            {{ t('common.retry') }}
          </Button>
        </template>
      </Banner>

      <!-- No server defined -->
      <i18n-t
        v-else-if="serversStore.items.length === 0"
        keypath="projectDetail.serverRow.empty"
        tag="p"
        class="px-4 py-6 text-center text-xs text-muted-foreground"
      >
        <template #add>
          <RouterLink to="/servers" class="text-primary hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">{{ t('projectDetail.serverRow.add') }}</RouterLink>
        </template>
      </i18n-t>

      <!-- VPS list with on/off toggles -->
      <div v-else class="divide-y divide-border/50">
        <div
          v-for="server in serversStore.items"
          :key="server.id"
          class="flex items-center gap-3 px-4 py-3"
        >
          <div class="flex-1 min-w-0">
            <div class="flex items-center gap-1.5 flex-wrap">
              <ServerStatusDot :dot="serverDot(serverStatus(server), false, serverStaleAge(server, now, t))" />
              <RouterLink
                :to="{ path: '/servers', query: { id: server.id } }"
                class="min-w-0 truncate text-xs font-medium hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                :title="t('projectDetail.serverRow.open', { label: server.label })"
              >{{ server.label }}</RouterLink>
              <span class="shrink-0 text-2xs text-muted-foreground">· {{ checkedText(server) }}</span>
              <Badge
                v-if="serverView(server).checked"
                tone="primary"
                size="xs"
                class="shrink-0"
              >{{ t('projectDetail.enabled') }}</Badge>
              <Badge v-if="server.has_passphrase" tone="neutral" size="xs" class="shrink-0">{{ t('projectDetail.passphrase') }}</Badge>
              <Badge v-if="server.protected" tone="error" size="xs" class="shrink-0">{{ t('servers.protection.badge') }}</Badge>
            </div>
            <p class="text-2xs text-muted-foreground font-mono truncate mt-0.5">
              {{ server.username }}@{{ server.host }}:{{ server.port }}
            </p>
          </div>
          <ToggleSwitch
            :checked="serverView(server).checked"
            :disabled="togglingServerId !== null || serverView(server).disabled"
            :loading="togglingServerId === server.id"
            :label="vpsLock ? t('projectDetail.lockedFeature') : enabledServerIds.has(server.id) ? t('projectDetail.disableForProject') : t('projectDetail.enableForProject')"
            @toggle="handleToggleDeployServer(server)"
          />
        </div>
      </div>
    </Card>
  </div>

  <!-- Tool permissions -->
  <div v-else class="max-w-lg space-y-5">
    <Card body-class="divide-y divide-border/50">
      <template #header>
        <ShieldCheck class="h-3.5 w-3.5 text-muted-foreground" />
        <span class="text-xs font-semibold">{{ t('projectDetail.toolPermissions') }}</span>
        <InfoTip :text="t('projectDetail.toolPermsIntro')" />
        <Button
          v-if="hasToolPerms"
          variant="destructive-ghost"
          size="xs"
          class="ml-auto"
          @click="resetAllToolPerms"
        >{{ t('projectDetail.resetAll') }}</Button>
      </template>

      <!-- Allow always -->
      <div class="px-4 py-3">
        <div class="flex items-center gap-2 mb-2">
          <CheckCircle2 class="h-3.5 w-3.5 text-success" />
          <span class="text-2xs font-semibold">{{ t('projectDetail.allowAlways') }}</span>
          <span class="text-2xs text-muted-foreground tabular-nums">{{ allowTools.length }}</span>
        </div>
        <div v-if="allowTools.length" class="space-y-1.5">
          <div
            v-for="tool in allowTools"
            :key="'allow-' + tool"
            class="flex items-center gap-2 rounded-md border border-border px-3 py-2"
          >
            <p class="flex-1 min-w-0 text-xs font-mono truncate" :title="tool">{{ tool }}</p>
            <Badge tone="success" size="xs" class="shrink-0">{{ t('projectDetail.allow') }}</Badge>
            <Button variant="ghost" size="xs" class="shrink-0" :title="t('projectDetail.flipToDeny')" @click="flipTool(tool, 'deny')">→ {{ t('projectDetail.deny') }}</Button>
            <Button variant="destructive-ghost" size="icon-sm" class="shrink-0" :title="t('projectDetail.revoke')" :aria-label="t('projectDetail.revoke')" @click="revokeTool(tool)">
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <p v-else class="text-2xs text-muted-foreground">{{ t('projectDetail.noTools') }}</p>
      </div>

      <!-- Deny always -->
      <div class="px-4 py-3">
        <div class="flex items-center gap-2 mb-2">
          <XCircle class="h-3.5 w-3.5 text-destructive" />
          <span class="text-2xs font-semibold">{{ t('projectDetail.denyAlways') }}</span>
          <span class="text-2xs text-muted-foreground tabular-nums">{{ denyTools.length }}</span>
        </div>
        <div v-if="denyTools.length" class="space-y-1.5">
          <div
            v-for="tool in denyTools"
            :key="'deny-' + tool"
            class="flex items-center gap-2 rounded-md border border-border px-3 py-2"
          >
            <p class="flex-1 min-w-0 text-xs font-mono truncate" :title="tool">{{ tool }}</p>
            <Badge tone="error" size="xs" class="shrink-0">{{ t('projectDetail.deny') }}</Badge>
            <Button variant="ghost" size="xs" class="shrink-0" :title="t('projectDetail.flipToAllow')" @click="flipTool(tool, 'allow')">→ {{ t('projectDetail.allow') }}</Button>
            <Button variant="destructive-ghost" size="icon-sm" class="shrink-0" :title="t('projectDetail.revoke')" :aria-label="t('projectDetail.revoke')" @click="revokeTool(tool)">
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <p v-else class="text-2xs text-muted-foreground">{{ t('projectDetail.noTools') }}</p>
      </div>
    </Card>
  </div>
</template>
