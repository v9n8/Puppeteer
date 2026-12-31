<script setup lang="ts">
// Servers screen, laid out like the Notes window: the sidebar lists the VPS
// servers (search, tag filter, folders by first tag) and the
// right pane shows the selected one in tabs (ServerDetail). The selection lives
// in the URL query — `?id=<id>` a server (`&tab=<tab>` past Overview, lib/serverTabs),
// `?new=1` a blank draft — so a reload reopens it.
import { computed, nextTick, onActivated, onDeactivated, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { HardDrive, Plus, RotateCw } from 'lucide-vue-next'
import { AppSelect, Badge, BetaBadge, Button, EmptyState } from '@/components/ui'
import ListDetailSidebar from '@/components/listDetail/ListDetailSidebar.vue'
import DetailEmpty from '@/components/listDetail/DetailEmpty.vue'
import ServerStatusDot from '@/components/servers/ServerStatusDot.vue'
import ServerDetail from '@/components/servers/ServerDetail.vue'
import type { ServerPrefill } from '@/components/servers/ServerConfigForm.vue'
import { useActivatedRefresh } from '@/composables/useActivatedRefresh'
import { useConfirm } from '@/composables/useConfirm'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { useTrashToast } from '@/composables/useTrashToast'
import { deleteWithImpact } from '@/lib/accountDelete'
import { errorText } from '@/lib/featureGate'
import { invoke } from '@/lib/tauri'
import { TRASH_COMMANDS } from '@/lib/trashKinds'
import { DEFAULT_SERVER_TAB, serverTabFromQuery, serverTabQuery, type ServerTabId } from '@/lib/serverTabs'
import { diagnose } from '@/lib/serverDiagnosis'
import { createServerTestLock } from '@/lib/serverTestLock'
import { visibleInterval } from '@/lib/visibleInterval'
import {
  allServerTags,
  filterServers,
  groupServers,
  LEGEND_DOTS,
  needsAutoTest,
  runLimited,
  serverCheckAge,
  serverDot,
  serverStaleAge,
  serverStatus,
  summarizeTests,
  TEST_CONCURRENCY,
} from '@/lib/serverRows'
import { useFeaturesStore } from '@/stores/features'
import { useServersStore, type TestConnectionResult, type VpsServer } from '@/stores/servers'

// Named explicitly: <KeepAlive :include> in App.vue matches on component name,
// and an inferred name is a build detail that minification can change.
defineOptions({ name: 'ServersView' })

const route = useRoute()
const router = useRouter()
const store = useServersStore()
const features = useFeaturesStore()
const { confirm } = useConfirm()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const trashToast = useTrashToast()
const { confirmImpact } = useImpactConfirm()
const { t } = useI18n()

// ── Sidebar ─────────────────────────────────────────────────────────────────

const search = ref('')
const tagFilter = ref('')

const tags = computed(() => allServerTags(store.items))
const tagOptions = computed(() => [
  { value: '', label: t('servers.list.allTags') },
  ...tags.value.map((tag) => ({ value: tag, label: tag })),
])
// The filtered tag left with its last server: show everything again.
watch(tags, (list) => {
  if (tagFilter.value && !list.includes(tagFilter.value)) tagFilter.value = ''
})

const groups = computed(() =>
  groupServers(
    filterServers(store.items, { search: search.value, tag: tagFilter.value }),
    t('servers.list.untagged'),
  ),
)

// ── Selection (URL query) ───────────────────────────────────────────────────

type Selection = { kind: 'none' } | { kind: 'server'; id: string } | { kind: 'new' }

const selection = ref<Selection>({ kind: 'none' })
/** Bumped per blank draft so ServerDetail remounts with a fresh form. */
const draftSeq = ref(0)
const draftPrefill = ref<ServerPrefill | null>(null)
const detailRef = ref<InstanceType<typeof ServerDetail> | null>(null)
/** The open server's tab; a draft shows only its form. */
const tab = ref<ServerTabId>(DEFAULT_SERVER_TAB)

function selectionQuery(sel: Selection): Record<string, string> {
  if (sel.kind === 'server') return { id: sel.id, ...serverTabQuery(tab.value) }
  if (sel.kind === 'new') return { new: '1' }
  return {}
}

function sameSelection(a: Selection, b: Selection): boolean {
  return a.kind === b.kind && (a.kind !== 'server' || a.id === (b as { id: string }).id)
}

// In-screen moves (already confirmed) set the selection first, then the URL,
// so the query watcher sees nothing new and only outside changes reach it.
// Another server (or the draft just saved) opens on Overview.
function navigate(sel: Selection) {
  if (!sameSelection(sel, selection.value)) tab.value = DEFAULT_SERVER_TAB
  selection.value = sel
  void router.replace({ query: selectionQuery(sel) })
}

// Only this route's query: a kept-alive screen still sees other routes'.
watch(
  () => (route.name === 'servers' ? route.query : null),
  async (query, before) => {
    if (!query) return
    // Back from another screen via a bare /servers link: keep what was open
    // (and any unsaved draft) rather than dropping it.
    if (before === null && Object.keys(query).length === 0 && selection.value.kind !== 'none') {
      void router.replace({ query: selectionQuery(selection.value) })
      return
    }
    const id = typeof query.id === 'string' ? query.id : ''
    const next: Selection = id ? { kind: 'server', id } : query.new === '1' ? { kind: 'new' } : { kind: 'none' }
    const nextTab = serverTabFromQuery(query.tab, next.kind !== 'server')
    // A tab change (or a link to the open server, which lands on its ?tab= or Overview)
    // keeps the form as it is, so it needs no confirm.
    if (sameSelection(next, selection.value)) {
      tab.value = nextTab
      return
    }
    // An outside ?id= / ?new=1 (e.g. a redirect) must not drop a dirty draft silently.
    if (!(await confirmDiscard())) {
      void router.replace({ query: selectionQuery(selection.value) })
      return
    }
    if (next.kind === 'new') {
      draftPrefill.value = null
      draftSeq.value++
    }
    tab.value = nextTab
    selection.value = next
  },
  { immediate: true },
)

const selectedId = computed(() => (selection.value.kind === 'server' ? selection.value.id : null))
const selectedServer = computed(() =>
  selectedId.value ? store.items.find((s) => s.id === selectedId.value) ?? null : null,
)
const detailKey = computed(() =>
  selection.value.kind === 'server' ? selection.value.id : `new-${draftSeq.value}`,
)

/** Leaving unsaved edits takes a confirm; true = go ahead. */
async function confirmDiscard(): Promise<boolean> {
  if (!detailRef.value?.dirty) return true
  return confirm({
    title: t('servers.detail.discardTitle'),
    message: t('servers.detail.discardMessage'),
    confirmLabel: t('servers.detail.discard'),
  })
}

async function select(id: string) {
  if (id === selectedId.value) return
  if (!(await confirmDiscard())) return
  navigate({ kind: 'server', id })
}

async function openDraft(prefill: ServerPrefill | null) {
  if (!(await confirmDiscard())) return
  draftPrefill.value = prefill
  draftSeq.value++
  navigate({ kind: 'new' })
}

function duplicate() {
  const s = selectedServer.value
  if (!s) return
  // No key file / passphrase: those are per-server secrets.
  void openDraft({
    label: t('servers.detail.copyLabel', { label: s.label }),
    host: s.host,
    port: s.port,
    username: s.username,
    auth_method: s.auth_method,
    tags: s.tags,
    // A copy of a Production server starts protected; the user can turn it off.
    protected: s.protected,
  })
}

function selectTab(id: ServerTabId) {
  tab.value = id
  void router.replace({ query: selectionQuery(selection.value) })
}

/** The server just created with "Save & test": its Overview offers the Project link once the test passes. */
const justCreatedId = ref<string | null>(null)

function onSaved(server: VpsServer, created: boolean) {
  // An edit can point the server elsewhere: an earlier outcome, or one still
  // on its way, no longer holds.
  testResults.delete(server.id)
  testSeq.set(server.id, (testSeq.get(server.id) ?? 0) + 1)
  // Editing an existing server never tests on its own; only a new one does.
  if (!created) return
  justCreatedId.value = server.id
  navigate({ kind: 'server', id: server.id })
  // The draft's pane (and the Save button with focus) is replaced by the new server's.
  void nextTick(() => detailRef.value?.focusTab('overview'))
  // A failed test leaves the server saved, with the diagnosis on its Overview.
  void testSelected()
}

// The Project link belongs to the save that made the server: leaving it drops the link.
watch(selectedId, (id) => {
  if (id !== justCreatedId.value) justCreatedId.value = null
})

// ── Load ────────────────────────────────────────────────────────────────────

const loaded = ref(false)

async function refresh() {
  await store.fetchServers()
  loaded.value = true
}

// Each show of the screen also re-tests what is out of date (no background timer).
async function load() {
  await refresh()
  if (!store.error) await autoTest()
}

// The age labels and stale dots read this clock, so they move while the screen
// stays open. It ticks only while the screen shows and never starts a test.
const CLOCK_TICK_MS = 60_000
const now = ref(Date.now())
let stopTick: (() => void) | null = null

function startClock() {
  now.value = Date.now()
  stopTick ??= visibleInterval(() => (now.value = Date.now()), CLOCK_TICK_MS)
}

function stopClock() {
  stopTick?.()
  stopTick = null
}

// The automatic test stops starting new tests once the cached screen is hidden.
let shown = false
onMounted(() => {
  shown = true
  startClock()
  void load()
})
onActivated(() => {
  shown = true
  startClock()
})
onDeactivated(() => {
  shown = false
  stopClock()
})
onUnmounted(() => {
  shown = false
  stopClock()
})

// Cached by <KeepAlive> (App.vue): onMounted fires once for the app's whole
// lifetime, so re-show the screen with fresh data instead of whatever it read
// the very first time.
useActivatedRefresh(() => load())

// A stale ?id= (deleted here or elsewhere) clears the selection.
watch([selectedId, selectedServer, loaded], () => {
  if (route.name !== 'servers' || !loaded.value || store.loading || store.error) return
  if (selectedId.value && !selectedServer.value) navigate({ kind: 'none' })
})

// ── Tests ───────────────────────────────────────────────────────────────────

/** Last result per server id, while the screen lives. */
const testResults = reactive(new Map<string, TestConnectionResult>())
const testingIds = reactive(new Set<string>())
/** Bumped per save: a test started before it must not report on the new settings. */
const testSeq = new Map<string, number>()
const testLock = createServerTestLock<TestConnectionResult>((id) => testSeq.get(id))
const testingAll = ref(false)

function dotOf(server: VpsServer) {
  return serverDot(serverStatus(server), testingIds.has(server.id), serverStaleAge(server, now.value, t))
}

/**
 * The row's line under the address: why it is offline, else how old the last
 * check is. It stays while a test runs (the dot spins), so rows never jump.
 */
function rowNote(server: VpsServer): string | null {
  if (serverStatus(server) === 'offline' && server.last_error_code) {
    return t(diagnose(server.last_error_code, null, server).titleKey)
  }
  const age = serverCheckAge(server, now.value, t)
  return age === null ? null : t('servers.freshness.checked', { age })
}

// Never rejects: a test that could not run becomes a failed result, so the
// detail pane's banner (and Test all's summary) reports it like any other failure.
// A server already being tested (Test all during its own test) shares that test,
// unless it started before a save: then this one waits for it and tests the new target.
// `reload: false` (a batch) updates only the tested row; the batch reloads the list once.
function runTest(id: string, reload = true): Promise<TestConnectionResult> {
  return testLock.run(id, () => probe(id, reload), true)
}

async function probe(id: string, reload: boolean): Promise<TestConnectionResult> {
  const seq = testSeq.get(id)
  testingIds.add(id)
  let result: TestConnectionResult
  try {
    result = await store.testConnection(id, { reload })
  } catch (e) {
    // The test did not run, so there is no diagnosis code: the error text is shown as is.
    result = { ok: false, message: errorText(e, t), code: null, detail: null }
  } finally {
    testingIds.delete(id)
  }
  if (testSeq.get(id) === seq) testResults.set(id, result)
  return result
}

// Trusting a new host key ends in a test, so it is the server's one test in flight: a Test
// or Test all meanwhile shares it, and it never rejects either. Confirmed while a test
// runs, it waits for that test, then trusts. A refusal (the key changed again, an entry
// shared with other hosts) says why and keeps the last result.
function trustHostKey(id: string, expected: string) {
  void testLock.run(id, () => trustAndProbe(id, expected), false)
}

async function trustAndProbe(id: string, expected: string): Promise<TestConnectionResult> {
  const seq = testSeq.get(id)
  testingIds.add(id)
  let result: TestConnectionResult
  try {
    result = await store.trustNewHostKey(id, expected)
  } catch (e) {
    toastError(e, { summary: t('servers.security.trust.failed') })
    return testResults.get(id) ?? { ok: false, message: errorText(e, t), code: null, detail: null }
  } finally {
    testingIds.delete(id)
  }
  if (testSeq.get(id) === seq) testResults.set(id, result)
  return result
}

async function testSelected() {
  if (!selectedId.value) return
  await runTest(selectedId.value)
}

/**
 * Runs `test` over `servers` a few at a time; the automatic test and "Test all"
 * share this one batch. Each test updates its own row; the list reloads once at the end.
 */
async function testBatch<R>(servers: VpsServer[], test: (server: VpsServer) => Promise<R>) {
  testingAll.value = true
  try {
    const results = await runLimited(servers, TEST_CONCURRENCY, test)
    await store.fetchServers()
    return results
  } finally {
    testingAll.value = false
  }
}

// Only while the screen is shown, and only what is unchecked or over 15 minutes
// old: the outcome shows on the rows, so no toast.
async function autoTest() {
  // Checked after the wait: a batch may have started meanwhile.
  if (!(await features.isOnAfterLoad('infra_access.vps')) || testingAll.value) return
  const at = Date.now()
  const due = store.items.filter((s) => !testingIds.has(s.id) && needsAutoTest(s, at))
  // Hidden mid-batch: the rest of the queue drains without ssh; the next show tests them.
  if (due.length > 0) await testBatch(due, async (s) => {
    if (shown) await runTest(s.id, false)
  })
}

async function testAll() {
  if (testingAll.value || store.items.length === 0) return
  // A user action: it finishes even if the screen is left meanwhile.
  const results = await testBatch(store.items, (s) => runTest(s.id, false))
  const { online, offline } = summarizeTests(results)
  const message = t('servers.list.toast.testAllSummary', { online, offline })
  if (offline === 0) toast.success(message)
  else toast.error(message)
}

// ── Delete ──────────────────────────────────────────────────────────────────

const deletingId = ref<string | null>(null)

// The server goes to the Trash (links and passphrase kept), and the toast undoes it.
// No confirm unless projects use it: then the impact dialog lists them first.
async function handleDelete(server: VpsServer) {
  deletingId.value = server.id
  try {
    const outcome = await deleteWithImpact({
      confirmImpact,
      preview: () => store.previewDeleteServer(server.id),
      apply: (fingerprint) => store.deleteServer(server.id, fingerprint),
      opLabel: t('infraImpact.op.trashServer'),
    })
    // Cancelled, or failed (the dialog already said why).
    if (outcome !== 'deleted') return
    testResults.delete(server.id)
    if (selectedId.value === server.id) navigate({ kind: 'none' })
    trashToast.movedToTrash(server.label, () =>
      invoke(TRASH_COMMANDS.restore, { kind: 'vps_server', id: server.id }),
    )
  } catch (e) {
    toastError(e, { summary: t('servers.list.toast.trashFailed') })
  } finally {
    deletingId.value = null
  }
}
</script>

<template>
  <div class="flex h-full min-h-0">
    <ListDetailSidebar
      v-model:search="search"
      :groups="groups"
      :selected-id="selectedId"
      collapse-key="puppeteer.servers.collapsedGroups"
      :search-placeholder="t('servers.list.searchPlaceholder')"
      :loading="store.loading && !loaded"
      :error="store.error"
      :empty-store="loaded && store.items.length === 0"
      :empty-title="t('servers.empty.title')"
      :empty-hint="t('servers.empty.hint')"
      @select="select"
      @add="openDraft(null)"
      @retry="refresh"
    >
      <template #toolbar>
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :disabled="testingAll || store.items.length === 0"
          :title="t('servers.list.testAll')"
          :aria-label="t('servers.list.testAll')"
          @click="testAll"
        >
          <RotateCw class="h-3.5 w-3.5" :class="testingAll && 'animate-spin'" />
        </Button>
        <BetaBadge />
      </template>
      <template #controls>
        <AppSelect v-model="tagFilter" size="sm" :options="tagOptions" :aria-label="t('servers.editor.tags')" />
      </template>
      <template #row="{ row }">
        <span class="flex min-w-0 items-center gap-2">
          <ServerStatusDot :dot="dotOf(row)" />
          <span class="min-w-0 truncate text-sm font-medium leading-snug">{{ row.label }}</span>
          <Badge v-if="row.protected" tone="error" size="xs" class="shrink-0">{{ t('servers.protection.badge') }}</Badge>
        </span>
        <span class="mt-1 truncate pl-4 font-mono text-2xs text-muted-foreground">
          {{ row.username }}@{{ row.host }}:{{ row.port }}
        </span>
        <span v-if="rowNote(row)" class="truncate pl-4 text-2xs text-muted-foreground">{{ rowNote(row) }}</span>
      </template>
      <template #footer>
        <div class="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-2xs text-muted-foreground">
          <span>{{ t('servers.list.statusLegend') }}</span>
          <span v-for="dot in LEGEND_DOTS" :key="dot.tone" class="flex items-center gap-1.5">
            <ServerStatusDot :dot="dot" />
            {{ t(dot.labelKey) }}
          </span>
        </div>
      </template>
    </ListDetailSidebar>

    <ServerDetail
      v-if="selection.kind === 'new' || selectedServer"
      ref="detailRef"
      :key="detailKey"
      :server="selection.kind === 'new' ? null : selectedServer"
      :prefill="selection.kind === 'new' ? draftPrefill : null"
      :test-result="selectedId ? testResults.get(selectedId) ?? null : null"
      :testing="!!selectedId && testingIds.has(selectedId)"
      :deleting="!!selectedId && deletingId === selectedId"
      :tab="tab"
      :now="now"
      :suggest-projects="!!selectedId && selectedId === justCreatedId"
      @update:tab="selectTab"
      @saved="onSaved"
      @test="testSelected"
      @trust-host-key="trustHostKey"
      @delete="selectedServer && handleDelete(selectedServer)"
      @duplicate="duplicate"
    />
    <div v-else-if="loaded && !store.error && store.items.length === 0" class="flex min-w-0 flex-1 items-center justify-center p-6">
      <EmptyState :icon="HardDrive" :title="t('servers.empty.title')" :hint="t('servers.empty.hint')">
        <Button size="md" class="mt-2" @click="openDraft(null)">
          <Plus class="h-4 w-4" />
          {{ t('servers.empty.addFirst') }}
        </Button>
      </EmptyState>
    </div>
    <DetailEmpty v-else :icon="HardDrive" :text="t('servers.list.noSelection')">
      <Button size="sm" class="mt-2" @click="openDraft(null)">
        <Plus class="h-3.5 w-3.5" />
        {{ t('servers.empty.add') }}
      </Button>
    </DetailEmpty>
  </div>
</template>
