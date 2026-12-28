<script setup lang="ts">
// Host-side Remote Control settings. Lets the Owner enable the feature and
// review the audit log; the relay, device name and master password it uses are
// in DeviceRelaySettings. A device is paired from the sidebar Remote dot
// (RemoteIndicator → RemoteSessionModal).
import { formatDateTime } from '@/lib/dateFormat'
import { onMounted, onUnmounted, ref, computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Card, Badge, InfoTip, ToggleSwitch, Spinner } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'
import { useRemoteControlStore } from '@/stores/remoteControl'
import { errorText } from '@/lib/featureGate'
import { visibleInterval } from '@/lib/visibleInterval'
import RemotePushSettings from './RemotePushSettings.vue'
import { Radio, Wifi, WifiOff, ShieldCheck, RefreshCw, Trash2 } from 'lucide-vue-next'

const store = useRemoteControlStore()
const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()
const clearingAudit = ref(false)

const togglingEnabled = ref(false)
const savingKeepAwake = ref(false)

let stopPoll: (() => void) | null = null

const status = computed(() => store.status)
const enabled = computed(() => status.value?.enabled ?? false)
const running = computed(() => status.value?.running ?? false)
const connected = computed(() => status.value?.connected ?? false)
const reconnecting = computed(() => status.value?.reconnecting ?? false)
const keepAwake = computed(() => status.value?.keep_awake ?? false)
// Can't start the agent without a relay to dial — allow turning OFF anytime, but
// only allow turning ON once a Relay URL has been saved.
const canToggle = computed(() => enabled.value || !!status.value?.relay_url?.trim())
// How a remote session is opened, in the (i) beside the switch. A tooltip is
// plain text, so the two names lose the bold the inline hint gave them.
const perRunHint = computed(() => t('remote.settings.perRunHint', {
  remote: t('remote.settings.remote'),
  masterPassword: t('remote.settings.masterPasswordInline'),
}))

async function load() {
  try {
    await store.refreshAll()
  } catch (e) {
    toastError(e, { summary: t('errors.remote.loadFailed') })
  }
}

async function onRefreshAudit() {
  try {
    await store.refreshAudit()
  } catch (e) {
    toast.error(t('remote.settings.refreshAuditFailed', { error: errorText(e, t) }))
  }
}

onMounted(() => {
  load()
  // Keep the status + audit trail reasonably fresh while the screen is open
  // (remote sessions come and go out-of-band from another device).
  stopPoll = visibleInterval(() => {
    store.refreshStatus().catch(() => {})
    store.refreshAudit().catch(() => {})
  }, 5000)
})

onUnmounted(() => {
  stopPoll?.()
})

async function toggleEnabled() {
  togglingEnabled.value = true
  try {
    if (enabled.value) {
      await store.disable()
      toast.success(t('remote.settings.toast.disabled'))
    } else {
      await store.enable()
      toast.success(t('remote.settings.toast.enabled'))
    }
  } catch (e) {
    toastError(e)
  } finally {
    togglingEnabled.value = false
  }
}

async function toggleKeepAwake() {
  if (savingKeepAwake.value) return
  savingKeepAwake.value = true
  try {
    await store.setKeepAwake(!keepAwake.value)
  } catch (e) {
    toastError(e, { summary: t('errors.remote.saveFailed') })
  } finally {
    savingKeepAwake.value = false
  }
}

async function clearAudit() {
  if (clearingAudit.value) return
  const ok = await confirm({
    title: t('remote.settings.confirmClearAudit.title'),
    message: t('remote.settings.confirmClearAudit.message'),
    confirmLabel: t('remote.settings.confirmClearAudit.confirmLabel'),
    variant: 'destructive',
  })
  if (!ok) return
  clearingAudit.value = true
  try {
    const removed = await store.clearAudit()
    toast.success(
      removed > 0
        ? t('remote.settings.toast.auditCleared', { count: removed })
        : t('remote.settings.toast.auditAlreadyEmpty'),
    )
  } catch (e) {
    toastError(e, { summary: t('errors.remote.auditClearFailed') })
  } finally {
    clearingAudit.value = false
  }
}

function fmtTime(ts: string | null): string {
  if (!ts) return '—'
  const d = new Date(ts)
  return Number.isNaN(d.getTime()) ? ts : formatDateTime(d)
}

function resultTone(r: string): 'success' | 'error' | 'neutral' {
  if (r === 'accepted') return 'success'
  if (r === 'rejected') return 'error'
  return 'neutral'
}
</script>

<template>
  <div class="space-y-6">
    <!-- Status + enable toggle -->
    <Card>
      <template #header>
        <Radio class="h-4 w-4 text-primary" />
        <div class="flex flex-1 items-center gap-2">
          <h3 class="text-sm font-semibold">{{ t('remote.settings.title') }}</h3>
          <InfoTip :text="t('remote.settings.intro')" />
        </div>
        <Badge v-if="enabled && connected" tone="success" class="gap-1">
          <Wifi class="h-3 w-3" /> {{ t('remote.settings.connected') }}
        </Badge>
        <Badge v-else-if="enabled && reconnecting" tone="warning" class="gap-1">
          <Spinner size="xs" /> {{ t('remote.settings.reconnecting') }}
        </Badge>
        <Badge v-else-if="enabled && running" tone="warning" class="gap-1">
          <WifiOff class="h-3 w-3" /> {{ t('remote.settings.waiting') }}
        </Badge>
        <Badge v-else tone="neutral">{{ t('remote.settings.off') }}</Badge>
      </template>
      <div class="p-4 space-y-4">
        <!-- Master on/off switch. This is the primary control for the feature,
             so it reads as a switch rather than competing with "Save settings". -->
        <div
          class="flex items-center justify-between gap-4 rounded-lg border border-border/60 bg-muted/20 px-3.5 py-3"
        >
          <div class="min-w-0">
            <div class="flex items-center gap-1.5">
              <p class="text-sm font-medium text-foreground">{{ t('remote.settings.enable') }}</p>
              <InfoTip :text="perRunHint" />
            </div>
            <p class="mt-0.5 text-2xs text-muted-foreground">
              <template v-if="enabled && connected">{{ t('remote.settings.state.connected') }}</template>
              <template v-else-if="enabled">{{ t('remote.settings.state.running') }}</template>
              <template v-else-if="!canToggle">{{ t('remote.settings.state.needsRelay') }}</template>
              <template v-else>{{ t('remote.settings.state.off') }}</template>
            </p>
          </div>
          <ToggleSwitch
            size="md"
            :checked="enabled"
            :label="t('remote.settings.enable')"
            :disabled="!canToggle"
            :loading="togglingEnabled"
            @toggle="toggleEnabled"
          />
        </div>

        <!-- Idle sleep drops the relay socket, so the phone loses the Host. -->
        <SettingsRow search-id="devices-remoteKeepAwake" :label="t('remote.settings.keepAwake')" :hint="t('remote.settings.keepAwakeHint')">
          <div class="flex min-[901px]:justify-end">
            <ToggleSwitch
              size="md"
              :checked="keepAwake"
              :disabled="!status || savingKeepAwake"
              :loading="savingKeepAwake"
              :label="t('remote.settings.keepAwake')"
              @toggle="toggleKeepAwake"
            />
          </div>
        </SettingsRow>
      </div>
    </Card>

    <!-- Web Push to paired phones -->
    <RemotePushSettings />

    <!-- Audit log -->
    <Card>
      <template #header>
        <ShieldCheck class="h-4 w-4 text-primary" />
        <h3 class="text-sm font-semibold flex-1">{{ t('remote.settings.auditLog') }}</h3>
        <div class="flex items-center gap-1">
          <Button
            variant="ghost"
            size="icon-sm"
            :title="t('common.refresh')"
            :aria-label="t('common.refresh')"
            @click="onRefreshAudit"
          >
            <RefreshCw class="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="destructive-ghost"
            size="icon-sm"
            :title="t('remote.settings.clearLog')"
            :aria-label="t('remote.settings.clearLog')"
            :disabled="clearingAudit || !store.audit.length"
            @click="clearAudit"
          >
            <Spinner v-if="clearingAudit" size="sm" />
            <Trash2 v-else class="h-3.5 w-3.5" />
          </Button>
        </div>
      </template>
      <div v-if="store.audit.length" class="max-h-80 overflow-auto">
        <table class="w-full text-xs">
          <thead class="sticky top-0 bg-muted/40 text-muted-foreground">
            <tr>
              <th class="px-3 py-2 text-left font-medium">{{ t('remote.settings.table.time') }}</th>
              <th class="px-3 py-2 text-left font-medium">{{ t('remote.settings.table.action') }}</th>
              <th class="px-3 py-2 text-left font-medium">{{ t('remote.settings.table.result') }}</th>
              <th class="px-3 py-2 text-left font-medium">{{ t('remote.settings.table.run') }}</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border/40">
            <tr v-for="a in store.audit" :key="a.id">
              <td class="px-3 py-1.5 whitespace-nowrap text-muted-foreground">{{ fmtTime(a.ts) }}</td>
              <td class="px-3 py-1.5 font-mono">{{ a.action }}</td>
              <td class="px-3 py-1.5">
                <Badge :tone="resultTone(a.result)" size="xs">{{ a.result }}</Badge>
                <span v-if="a.reason" class="ml-1 text-muted-foreground">{{ a.reason }}</span>
              </td>
              <td class="px-3 py-1.5 font-mono text-muted-foreground">
                {{ a.run_id ? a.run_id.slice(0, 8) : '—' }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-else class="px-4 py-6 text-center text-xs text-muted-foreground">
        {{ t('remote.settings.noActivity') }}
      </div>
    </Card>
  </div>
</template>
