<script setup lang="ts">
// Right pane of the Servers screen: one server's header (status dot, title that
// follows the Label field, address and status, ⋯ menu) over its tabs
// (lib/serverTabs): Overview, Configuration, Projects, Activity, Security. A new draft (`server`
// null) shows only the form, with no tab strip. The tab is the host's (it lives
// in the URL); the form stays mounted on every tab, so switching tabs never
// loses what is being typed, and `dirty` still guards leaving the server.
// Tests and deletes go through the host, which also remembers each server's
// last test result while the screen lives.
import { computed, nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { Copy, CopyPlus, MoreHorizontal, Trash2 } from 'lucide-vue-next'
import { Badge, Button, DropdownItem, DropdownMenu, DropdownSeparator } from '@/components/ui'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import { useToast } from '@/composables/useToast'
import ServerConfigForm, { type ServerPrefill } from '@/components/servers/ServerConfigForm.vue'
import ServerActivity from '@/components/servers/ServerActivity.vue'
import ServerOverview from '@/components/servers/ServerOverview.vue'
import ServerProjects from '@/components/servers/ServerProjects.vue'
import ServerSecurity from '@/components/servers/ServerSecurity.vue'
import ServerStatusDot from '@/components/servers/ServerStatusDot.vue'
import { serverCheckAge, serverDot, serverStaleAge, serverStatus, sshCommand } from '@/lib/serverRows'
import { DEFAULT_SERVER_TAB, serverTabFromQuery, visibleServerTabs, type ServerTabId } from '@/lib/serverTabs'
import { onTablistKeydown } from '@/lib/tablistKeys'
import { backendErrorText } from '@/lib/backendError'
import type { TestConnectionResult, VpsServer } from '@/stores/servers'

const props = withDefaults(
  defineProps<{
    /** null = a new, unsaved draft. */
    server: VpsServer | null
    /** Seeds a new draft (Duplicate). */
    prefill?: ServerPrefill | null
    testResult?: TestConnectionResult | null
    testing?: boolean
    deleting?: boolean
    tab?: ServerTabId
    /** Just created with "Save & test": Overview offers the Projects tab once the test passes. */
    suggestProjects?: boolean
    /** The Servers screen's display clock (epoch ms; ServersView ticks it while shown): check ages and the stale dot follow it. */
    now: number
  }>(),
  { prefill: null, testResult: null, testing: false, deleting: false, tab: DEFAULT_SERVER_TAB, suggestProjects: false },
)

const emit = defineEmits<{
  saved: [server: VpsServer, created: boolean]
  test: []
  trustHostKey: [serverId: string, expected: string]
  delete: []
  duplicate: []
  'update:tab': [tab: ServerTabId]
}>()

const { toast } = useToast()
const { t } = useI18n()

const formRef = ref<InstanceType<typeof ServerConfigForm> | null>(null)
const dirty = computed(() => formRef.value?.dirty ?? false)

// The control that had focus can be gone once the tab changes (the Overview's
// Project link, or a just-saved draft's form): focus goes to the tab instead.
function focusTab(id: ServerTabId) {
  void nextTick(() => document.getElementById(`server-tab-${id}`)?.focus())
}

function openProjects() {
  emit('update:tab', 'projects')
  focusTab('projects')
}

defineExpose({ dirty, focusTab })

const liveLabel = ref(props.server?.label ?? props.prefill?.label ?? '')

const tabs = computed(() => visibleServerTabs(!props.server))
const active = computed(() => serverTabFromQuery(props.tab, !props.server))
const showTabs = computed(() => tabs.value.length > 1)

// Anywhere in the pane (also with focus on the tab strip), as long as the form shows.
// Always swallowed in the pane, or the webview opens its own "save page" dialog.
function onKeydown(e: KeyboardEvent) {
  if (!(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 's') return
  e.preventDefault()
  if (active.value === 'config') void formRef.value?.save()
}

// ── Header ──────────────────────────────────────────────────────────────────

const meta = computed(() => {
  const s = props.server
  if (!s) return t('servers.detail.unsavedMeta')
  const now = props.now
  const status = serverStatus(s)
  // Like the dot: a check over a day old no longer says how the server is.
  const statusText = serverStaleAge(s, now, t) !== null
    ? t('servers.freshness.stale')
    : status === 'unknown' ? t('servers.list.status.notChecked') : t(`servers.list.status.${status}`)
  const parts = [`${s.username}@${s.host}:${s.port}`, statusText]
  const age = serverCheckAge(s, now, t)
  if (age !== null) parts.push(t('servers.detail.checked', { age }))
  return parts.join(' · ')
})

async function copySsh() {
  if (!props.server) return
  try {
    await navigator.clipboard.writeText(sshCommand(props.server))
    toast.success(t('servers.detail.sshCopied'))
  } catch (e) {
    toast.error(t('common.copyFailed'), undefined, undefined, backendErrorText(e, t))
  }
}
</script>

<template>
  <!-- eslint-disable-next-line vuejs-accessibility/no-static-element-interactions -- not a control: it only catches Ctrl/Cmd+S bubbling up from the focused control inside, which already handles its own keys -->
  <section class="flex min-h-0 min-w-0 flex-1 flex-col" @keydown="onKeydown">
    <DetailHeader :title="liveLabel" :placeholder="t('servers.detail.newTitle')">
      <template v-if="server" #leading>
        <ServerStatusDot :dot="serverDot(serverStatus(server), testing, serverStaleAge(server, now, t))" />
      </template>
      <template #meta>{{ meta }}</template>
      <template v-if="server" #actions>
        <Badge v-if="server.protected" tone="error" size="xs" class="shrink-0">{{ t('servers.protection.badge') }}</Badge>
        <DropdownMenu align="right">
          <template #trigger>
            <Button variant="outline" size="icon" :title="t('servers.detail.moreActions')" :aria-label="t('servers.detail.moreActions')">
              <MoreHorizontal class="h-3.5 w-3.5" />
            </Button>
          </template>
          <DropdownItem @click="copySsh">
            <Copy class="h-3.5 w-3.5" />
            {{ t('servers.detail.copySsh') }}
          </DropdownItem>
          <DropdownItem @click="emit('duplicate')">
            <CopyPlus class="h-3.5 w-3.5" />
            {{ t('servers.detail.duplicate') }}
          </DropdownItem>
          <DropdownSeparator />
          <DropdownItem variant="destructive" :disabled="deleting" @click="emit('delete')">
            <Trash2 class="h-3.5 w-3.5" />
            {{ t('common.delete') }}
          </DropdownItem>
        </DropdownMenu>
      </template>
    </DetailHeader>

    <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
    <div v-if="showTabs" class="flex shrink-0 gap-1 overflow-x-auto border-b border-border bg-card px-4" role="tablist" :aria-label="liveLabel || t('servers.detail.newTitle')" @keydown="onTablistKeydown">
      <button
        v-for="x in tabs"
        :id="`server-tab-${x.id}`"
        :key="x.id"
        type="button"
        role="tab"
        :aria-selected="active === x.id"
        :aria-controls="active === x.id ? 'server-panel' : undefined"
        :tabindex="active === x.id ? 0 : -1"
        class="flex h-9 shrink-0 cursor-pointer items-center gap-1.5 border-b-2 px-2.5 text-sm font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="active === x.id
          ? 'border-primary text-foreground'
          : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="emit('update:tab', x.id)"
      >
        {{ t(x.labelKey) }}
        <!-- The Save bar is out of sight on the other tabs: unsaved edits still show here. -->
        <span
          v-if="x.id === 'config' && dirty"
          class="h-1.5 w-1.5 rounded-full bg-primary"
          role="img"
          :title="t('servers.tabs.unsaved')"
          :aria-label="t('servers.tabs.unsaved')"
        />
      </button>
    </div>

    <div
      id="server-panel"
      :role="showTabs ? 'tabpanel' : undefined"
      :aria-labelledby="showTabs ? `server-tab-${active}` : undefined"
      class="min-h-0 flex-1 overflow-y-auto px-5"
    >
      <div class="max-w-2xl">
        <ServerConfigForm
          v-show="active === 'config'"
          ref="formRef"
          :server="server"
          :prefill="prefill"
          @saved="(s, created) => emit('saved', s, created)"
          @label="liveLabel = $event"
        />
        <ServerOverview
          v-if="server && active === 'overview'"
          :server="server"
          :test-result="testResult"
          :testing="testing"
          :now="now"
          :suggest-projects="suggestProjects"
          @test="emit('test')"
          @copy-ssh="copySsh"
          @open-projects="openProjects"
          @trust-host-key="(id, expected) => emit('trustHostKey', id, expected)"
        />
        <ServerProjects v-else-if="server && active === 'projects'" :server-id="server.id" />
        <ServerActivity v-else-if="server && active === 'activity'" :server-id="server.id" />
        <ServerSecurity v-else-if="server && active === 'security'" :server="server" />
      </div>
    </div>
  </section>
</template>
