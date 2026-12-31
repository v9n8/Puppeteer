<script setup lang="ts">
// Web Push to paired phones (docs/remote-mobile-push-spec.md): which kinds of
// event this Host notifies about (only while the user is away from the
// computer, by default), the devices that subscribed from the phone
// controller, and a test send. Devices subscribe themselves from the phone's
// Inbox; here they can only be removed. A device the Host removed on its own
// (the push service gave up on it) stays listed, dimmed, for a week with why.
import { formatDateTime } from '@/lib/dateFormat'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button, Card, InfoTip, Spinner, ToggleSwitch } from '@/components/ui'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useConfirm } from '@/composables/useConfirm'
import { useToast } from '@/composables/useToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { visibleInterval } from '@/lib/visibleInterval'
import { pushDeviceLine, type PushDeviceStatusInput } from '@/lib/remotePushDevices'
import { BellRing, Send, Smartphone, Trash2 } from 'lucide-vue-next'

interface PushEvents {
  pending: boolean
  done: boolean
  failed: boolean
  stuck: boolean
}
interface PushDevice extends PushDeviceStatusInput {
  id: string
  label: string
  created_at: string
  last_ok_at: string | null
}
interface PushOverview {
  devices: PushDevice[]
  events: PushEvents
  away_only: boolean
}

const KINDS = ['pending', 'done', 'failed', 'stuck'] as const

const { t } = useI18n()
const { confirm } = useConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()

const devices = ref<PushDevice[]>([])
const events = ref<PushEvents>({ pending: true, done: true, failed: true, stuck: true })
const awayOnly = ref(true)
const loaded = ref(false)
const busyId = ref<string | null>(null)
const rows = computed(() => devices.value.map((d) => ({ d, line: pushDeviceLine(d) })))
let stopPoll: (() => void) | null = null

async function load() {
  try {
    const o = await invoke<PushOverview>('remote_push_overview')
    devices.value = o.devices
    events.value = o.events
    awayOnly.value = o.away_only
    loaded.value = true
  } catch (e) {
    toastError(e, { summary: t('errors.remote.pushLoadFailed') })
  }
}

onMounted(() => {
  load()
  // Phones subscribe out-of-band; keep the list current while open.
  stopPoll = visibleInterval(() => load(), 10_000)
})
onUnmounted(() => {
  stopPoll?.()
})

async function toggleKind(kind: (typeof KINDS)[number]) {
  const next = { ...events.value, [kind]: !events.value[kind] }
  const prev = events.value
  events.value = next
  try {
    await invoke('remote_push_set_events', { events: next })
  } catch (e) {
    events.value = prev
    toastError(e, { summary: t('errors.remote.pushSaveFailed') })
  }
}

async function toggleAwayOnly() {
  const next = !awayOnly.value
  awayOnly.value = next
  try {
    await invoke('remote_push_set_away_only', { on: next })
  } catch (e) {
    awayOnly.value = !next
    toastError(e, { summary: t('errors.remote.pushSaveFailed') })
  }
}

async function test(d: PushDevice) {
  busyId.value = d.id
  try {
    await invoke('remote_push_test', { id: d.id })
    toast.success(t('remote.push.toast.testSent', { label: d.label || t('remote.push.unnamed') }))
  } catch (e) {
    const reason = String(e)
    toastError(e, {
      fallback: reason === 'not_found'
        ? t('remote.push.toast.gone')
        : t('remote.push.toast.testFailed', { reason: errorText(reason, t) }),
    })
  } finally {
    busyId.value = null
    load()
  }
}

async function remove(d: PushDevice) {
  const ok = await confirm({
    title: t('remote.push.removeTitle'),
    message: t('remote.push.removeAsk', { label: d.label }),
    confirmLabel: t('remote.push.remove'),
  })
  if (!ok) return
  busyId.value = d.id
  try {
    await invoke('remote_push_remove', { id: d.id })
    devices.value = devices.value.filter((x) => x.id !== d.id)
    toast.success(t('remote.push.toast.removed', { label: d.label || t('remote.push.unnamed') }))
  } catch (e) {
    toastError(e, { summary: t('errors.remote.pushRemoveFailed') })
  } finally {
    busyId.value = null
  }
}

function fmtTime(ts: string | null): string {
  if (!ts) return t('remote.push.never')
  const d = new Date(ts)
  return Number.isNaN(d.getTime()) ? ts : formatDateTime(d)
}
</script>

<template>
  <Card>
    <template #header>
      <BellRing class="h-4 w-4 text-primary" />
      <h3 class="text-sm font-semibold">{{ t('remote.push.title') }}</h3>
      <InfoTip :text="t('remote.push.intro')" />
    </template>
    <div class="p-4 space-y-4">
      <div class="space-y-3">
        <SettingsRow :label="t('remote.push.awayOnly')" :hint="t('remote.push.awayOnlyHint')">
          <div class="flex min-[901px]:justify-end">
            <ToggleSwitch
              size="md"
              :checked="awayOnly"
              :label="t('remote.push.awayOnly')"
              :disabled="!loaded"
              @toggle="toggleAwayOnly"
            />
          </div>
        </SettingsRow>
        <SettingsRow v-for="k in KINDS" :key="k" :label="t(`remote.push.kinds.${k}`)" :hint="t(`remote.push.kindHints.${k}`)">
          <div class="flex min-[901px]:justify-end">
            <ToggleSwitch
              size="md"
              :checked="events[k]"
              :label="t(`remote.push.kinds.${k}`)"
              :disabled="!loaded"
              @toggle="toggleKind(k)"
            />
          </div>
        </SettingsRow>
      </div>

      <div class="border-t border-border/50 pt-3">
        <p class="mb-2 text-xs font-medium text-foreground">{{ t('remote.push.devices') }}</p>
        <p v-if="loaded && !devices.length" class="text-2xs text-muted-foreground">
          {{ t('remote.push.noDevices') }}
        </p>
        <ul v-else class="divide-y divide-border/50 rounded-lg border border-border/60">
          <li
            v-for="{ d, line } in rows"
            :key="d.id"
            class="flex items-center gap-3 px-3 py-2"
            :class="{ 'opacity-60': line.kind === 'removed' }"
          >
            <Smartphone class="h-4 w-4 shrink-0 text-muted-foreground" />
            <div class="min-w-0 flex-1">
              <p class="truncate text-xs font-medium text-foreground">{{ d.label || t('remote.push.unnamed') }}</p>
              <p v-if="line.kind === 'removed'" class="text-2xs text-muted-foreground">
                {{ t(line.key) }} {{ t('remote.push.removedHint') }}
              </p>
              <template v-else>
                <p class="text-2xs text-muted-foreground">
                  {{ t('remote.push.added', { at: fmtTime(d.created_at) }) }} ·
                  {{ t('remote.push.lastOk', { at: fmtTime(d.last_ok_at) }) }}
                </p>
                <p v-if="line.kind === 'error'" class="break-words text-2xs text-destructive">
                  {{ line.at
                    ? t('remote.push.lastError', { at: fmtTime(line.at), reason: line.reason })
                    : t('remote.push.lastErrorNoTime', { reason: line.reason }) }}
                </p>
              </template>
            </div>
            <Button
              v-if="line.kind !== 'removed'"
              variant="ghost"
              size="icon-sm"
              :title="t('remote.push.test')"
              :aria-label="t('remote.push.test')"
              :disabled="busyId === d.id"
              @click="test(d)"
            >
              <Spinner v-if="busyId === d.id" size="sm" />
              <Send v-else class="h-3.5 w-3.5" />
            </Button>
            <Button
              v-if="line.kind !== 'removed'"
              variant="destructive-ghost"
              size="icon-sm"
              :title="t('remote.push.remove')"
              :aria-label="t('remote.push.remove')"
              :disabled="busyId === d.id"
              @click="remove(d)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </li>
        </ul>
      </div>
    </div>
  </Card>
</template>
