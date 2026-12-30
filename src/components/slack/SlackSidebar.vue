<script setup lang="ts">
// Left pane of the Slack threads window, laid out like Slack's sidebar: search
// + the window's pin / reload (the window has no custom titlebar), project
// filter + "Add thread" (a menu when several sources can add: Slack link,
// Telegram import), an All | Linked | Not linked session filter,
// then a workspace → #channel tree (each header collapsible, remembered in
// localStorage) of thread rows. A row shows the title, the last reply's age
// (full date in the tooltip), a new-message badge, a status mark (spinner /
// error / warning), a link mark with the linked-session count and an "Old"
// badge for legacy rows.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  ChevronDown,
  ChevronRight,
  Folder,
  Hash,
  Link2,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  RotateCw,
  Search,
  X,
} from 'lucide-vue-next'
import { AppSelect, Banner, Button, CountPill, DropdownItem, DropdownMenu, Input, SegmentedControl } from '@/components/ui'
import { relativeAge } from '@/lib/itemText'
import { enterUnlessIme } from '@/lib/imeKey'
import { formatFullDate, groupThreads } from '@/lib/slackThreadUtils'
import type { SlackThreadProgress, SlackThreadSummary } from '@/stores/slackThreads'
import type { ThreadSource } from '@/lib/channelTypes'
import { emptyHintKey, showsSourceFilter, sourceIcon, threadSourceOf, type AddAction, type SourceFilter } from '@/lib/threadSources'
import SlackStatusIcon from './SlackStatusIcon.vue'
import { listPaneClass, listPaneHeadClass } from '@/components/listDetail/rowStyles'

const props = defineProps<{
  /** Already filtered by project / search. */
  threads: SlackThreadSummary[]
  /** True when there are no threads at all (vs. none matching the filters). */
  emptyStore: boolean
  selectedId: string | null
  progress: Record<string, SlackThreadProgress>
  projectOptions: { value: string; label: string }[]
  /** The list failed to load (shown above the tree with a retry). */
  error: string | null
  /** Window pinned above other apps (useFloatingWindow). */
  pinned: boolean
  /** The main window's Slack screen: no pin (that belongs to the window). */
  hidePin?: boolean
  /** A full reload is in flight. */
  reloading: boolean
  /** Chat sources that are on (lib/threadSources): the source filter's options. */
  sources: ThreadSource[]
  /** What Add offers (lib/threadSources addActions). */
  addActions: AddAction[]
}>()

const search = defineModel<string>('search', { required: true })
const projectFilter = defineModel<string>('project', { required: true })
/** '' = all, else only threads linked / not linked to a session. */
const linkFilter = defineModel<'' | 'linked' | 'unlinked'>('link', { required: true })
const sourceFilter = defineModel<SourceFilter>('source', { required: true })

const LINK_FILTERS = [
  { value: '', label: 'slackThread.sidebar.linkAll' },
  { value: 'linked', label: 'slackThread.sidebar.linked' },
  { value: 'unlinked', label: 'slackThread.sidebar.unlinked' },
] as const

const emit = defineEmits<{
  select: [id: string]
  add: [action: AddAction]
  retry: []
  /** Enter in the search box: search now instead of after the pause. */
  submit: []
  togglePin: []
  reload: []
}>()

const { t } = useI18n()
const linkFilterOptions = computed(() => LINK_FILTERS.map((f) => ({ value: f.value, label: t(f.label) })))
const ADD_LABELS: Record<AddAction, string> = {
  slackLink: 'slackThread.add.title',
  telegramImport: 'slackThread.telegram.import',
  telegramBot: 'slackThread.telegram.fromBot',
}
const ADD_SOURCES: Record<AddAction, ThreadSource> = { slackLink: 'slack', telegramImport: 'telegram', telegramBot: 'telegram' }
// The link action adds Slack and Discord links: named and drawn for what it accepts.
function addLabel(action: AddAction): string {
  return action === 'slackLink' && props.sources.includes('discord') ? 'slackThread.add.titleLink' : ADD_LABELS[action]
}
function addSource(action: AddAction): ThreadSource {
  return action === 'slackLink' && !props.sources.includes('slack') ? 'discord' : ADD_SOURCES[action]
}
const sourceFilterOptions = computed(() => [
  { value: 'all' as SourceFilter, label: t('slackThread.sourceFilter.all') },
  ...props.sources.map((s) => ({ value: s as SourceFilter, label: t(`channels.types.${s}`) })),
])

const COLLAPSED_KEY = 'slackThreads.collapsed'

function loadCollapsed(): Set<string> {
  try {
    const raw = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? '[]')
    return new Set(Array.isArray(raw) ? raw.filter((x) => typeof x === 'string') : [])
  } catch {
    return new Set()
  }
}

const collapsed = ref<Set<string>>(loadCollapsed())

function toggle(key: string) {
  const next = new Set(collapsed.value)
  if (next.has(key)) next.delete(key)
  else next.add(key)
  collapsed.value = next
  try {
    localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]))
  } catch {
    /* storage unavailable */
  }
}

const tree = computed(() => groupThreads(props.threads))

function rowAge(th: SlackThreadSummary): string {
  return relativeAge(th.lastReplyAt ?? th.updatedAt)
}

function rowAgeTitle(th: SlackThreadSummary): string {
  return formatFullDate(th.lastReplyAt ?? th.updatedAt)
}
</script>

<template>
  <aside class="w-[260px]" :class="listPaneClass">
    <!-- Search + pin / reload, filter + add -->
    <div class="space-y-2 px-3 py-3" :class="listPaneHeadClass">
      <div class="flex items-center gap-1.5">
        <div class="relative min-w-0 flex-1">
          <Search
            class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <Input
            v-model="search"
            leading-icon
            trailing-action
            :placeholder="t('slackThread.sidebar.search')"
            :aria-label="t('common.search')"
            @keydown.enter="enterUnlessIme($event, () => emit('submit'))"
          />
          <button
            v-if="search"
            type="button"
            class="absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
            :title="t('item.clearSearch')"
            :aria-label="t('item.clearSearch')"
            @click="search = ''"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </div>
        <Button
          v-if="!hidePin"
          :variant="pinned ? 'primary' : 'outline'"
          size="icon"
          class="shrink-0"
          :aria-pressed="pinned"
          :title="pinned ? t('item.unpin') : t('item.pin')"
          :aria-label="pinned ? t('item.unpin') : t('item.pin')"
          @click="emit('togglePin')"
        >
          <component :is="pinned ? Pin : PinOff" class="h-3.5 w-3.5" />
        </Button>
        <!-- Reload the list + open thread from the DB (the MCP sidecar writes without events). -->
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :disabled="reloading"
          :title="t('item.reload')"
          :aria-label="t('item.reload')"
          @click="emit('reload')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="{ 'animate-spin': reloading }" />
        </Button>
      </div>
      <div class="flex items-center gap-1.5">
        <div class="min-w-0 flex-1">
          <AppSelect v-model="projectFilter" :options="projectOptions" size="sm" :aria-label="t('item.fieldProject')">
            <template #leading>
              <Folder class="h-3.5 w-3.5 text-muted-foreground" />
            </template>
          </AppSelect>
        </div>
        <DropdownMenu v-if="addActions.length > 1" align="right" class="shrink-0">
          <template #trigger>
            <Button size="sm" :title="t('slackThread.sidebar.add')">
              <Plus class="h-3.5 w-3.5" />
              {{ t('slackThread.sidebar.add') }}
            </Button>
          </template>
          <DropdownItem v-for="action in addActions" :key="action" @click="emit('add', action)">
            <component :is="sourceIcon(addSource(action))" class="h-3.5 w-3.5 text-muted-foreground" />
            {{ t(addLabel(action)) }}
          </DropdownItem>
        </DropdownMenu>
        <!-- One source (or none on: the Slack add flow as before). -->
        <Button
          v-else
          size="sm"
          class="shrink-0"
          :title="t('slackThread.sidebar.add')"
          @click="emit('add', addActions[0] ?? 'slackLink')"
        >
          <Plus class="h-3.5 w-3.5" />
          {{ t('slackThread.sidebar.add') }}
        </Button>
      </div>
      <SegmentedControl
        v-model="linkFilter"
        :options="linkFilterOptions"
        :aria-label="t('slackThread.sidebar.linkFilter')"
      />
      <SegmentedControl
        v-if="showsSourceFilter(sources)"
        v-model="sourceFilter"
        :options="sourceFilterOptions"
        :aria-label="t('slackThread.sourceFilter.label')"
      />
    </div>

    <!-- Tree -->
    <div class="min-h-0 flex-1 overflow-y-auto px-2 py-2">
      <Banner v-if="error" tone="destructive" class="mb-2">
        {{ error }}
        <template #actions>
          <Button
            variant="ghost"
            size="icon-xs"
            :title="t('slackThread.banner.retry')"
            :aria-label="t('slackThread.banner.retry')"
            @click="emit('retry')"
          >
            <RotateCw class="h-3 w-3" />
          </Button>
        </template>
      </Banner>
      <div v-if="emptyStore && !error" class="px-3 py-8 text-center">
        <p class="text-xs text-muted-foreground">{{ t('slackThread.sidebar.empty') }}</p>
        <p class="mt-1 text-2xs text-muted-foreground">{{ t(emptyHintKey(sources)) }}</p>
      </div>
      <p v-else-if="threads.length === 0" class="px-3 py-8 text-center text-2xs text-muted-foreground">
        {{ t('slackThread.sidebar.noResults') }}
      </p>

      <div v-for="ws in tree" v-else :key="ws.key" class="mb-2">
        <button
          type="button"
          class="flex w-full cursor-pointer items-center gap-1 rounded px-1.5 py-1 text-left text-sm font-semibold text-foreground hover:bg-accent/50"
          :aria-expanded="!collapsed.has(ws.key)"
          :title="collapsed.has(ws.key) ? t('slackThread.sidebar.expand') : t('slackThread.sidebar.collapse')"
          @click="toggle(ws.key)"
        >
          <component
            :is="collapsed.has(ws.key) ? ChevronRight : ChevronDown"
            class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
          />
          <span class="truncate">{{ ws.label ?? t('slackThread.sidebar.other') }}</span>
        </button>

        <template v-if="!collapsed.has(ws.key)">
          <div v-for="ch in ws.channels" :key="ch.key" class="mt-0.5">
            <button
              type="button"
              class="flex w-full cursor-pointer items-center gap-1 rounded py-1 pl-4 pr-1.5 text-left text-xs text-muted-foreground hover:bg-accent/50 hover:text-foreground"
              :aria-expanded="!collapsed.has(ch.key)"
              @click="toggle(ch.key)"
            >
              <component
                :is="collapsed.has(ch.key) ? ChevronRight : ChevronDown"
                class="h-3 w-3 shrink-0"
              />
              <Hash v-if="ch.label" class="h-3 w-3 shrink-0" />
              <span class="truncate font-medium">
                {{ ch.label ? ch.label.slice(1) : t('slackThread.sidebar.other') }}
              </span>
            </button>

            <ul v-if="!collapsed.has(ch.key)" class="mt-px space-y-px">
              <li v-for="th in ch.threads" :key="th.id">
                <button
                  type="button"
                  class="group flex w-full cursor-pointer items-center gap-1.5 min-h-8 rounded-sm py-0 pl-7 pr-2 text-left transition-colors"
                  :class="th.id === selectedId
                    ? 'bg-accent text-foreground'
                    : 'text-foreground/85 hover:bg-accent'"
                  :title="th.preview || th.title"
                  @click="emit('select', th.id)"
                >
                  <component :is="sourceIcon(threadSourceOf(th))" class="h-3 w-3 shrink-0 text-muted-foreground" />
                  <span
                    class="min-w-0 flex-1 truncate text-sm"
                    :class="th.newCount > 0 ? 'font-semibold text-foreground' : ''"
                  >
                    {{ th.title || t('slackThread.untitled') }}
                  </span>
                  <span
                    v-if="th.legacy"
                    class="shrink-0 rounded border border-border px-1 text-2xs font-semibold text-muted-foreground"
                  >
                    {{ t('slackThread.legacy.badge') }}
                  </span>
                  <SlackStatusIcon :thread="th" :progress="progress[th.id]" />
                  <span
                    v-if="th.linkedRunCount > 0"
                    class="flex shrink-0 items-center gap-0.5 text-2xs tabular-nums text-muted-foreground"
                    :title="t('sessionLink.linkedCount', th.linkedRunCount)"
                  >
                    <Link2 class="h-3 w-3" />
                    <template v-if="th.linkedRunCount > 1">{{ th.linkedRunCount }}</template>
                  </span>
                  <CountPill
                    v-if="th.newCount > 0"
                    size="sm"
                    tone="primary"
                    :label="t('slackThread.sidebar.newCount', { count: th.newCount })"
                  >
                    {{ th.newCount }}
                  </CountPill>
                  <span
                    class="shrink-0 text-2xs tabular-nums text-muted-foreground"
                    :title="rowAgeTitle(th)"
                  >
                    {{ rowAge(th) }}
                  </span>
                </button>
              </li>
            </ul>
          </div>
        </template>
      </div>
    </div>
  </aside>
</template>
