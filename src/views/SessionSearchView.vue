<script setup lang="ts">
// Search across sessions: one box over the prompts and replies of every run of
// every project (mirrored CLI sessions included), from the index `search_sessions`
// keeps (sessions.cross_session_search). Hits are listed per run; picking one opens
// the run at that message, with the query highlighted (RunView reads it back).
// A pasted session id or run id (or a prefix of one) also lists the runs it names
// above the text hits; picking one opens the run (a side chat's main session).
//
// `?q=` (from the command palette's "Search in all sessions" row, or ⌘⇧F with
// text typed) fills the box and searches at once.
//
// In App.vue's KeepAlive list, so the query and results are still there after
// opening a hit; re-entry runs the search again for anything indexed since.
import { computed, nextTick, onActivated, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { Search, X } from 'lucide-vue-next'
import { AppSelect, Badge, Banner, Button, Input, PageHeader } from '@/components/ui'
import { useActivatedRefresh } from '@/composables/useActivatedRefresh'
import { useDebouncedSearch } from '@/composables/useDebouncedSearch'
import { useProjectsStore } from '@/stores/projects'
import { invoke } from '@/lib/tauri'
import { errorText } from '@/lib/featureGate'
import { formatRunTimestamp, relativeAge } from '@/lib/runDisplay'
import {
  CMD_SEARCH_SESSIONS,
  distinctRunCount,
  groupSessionHits,
  hitRouteQuery,
  searchRows,
  snippetParts,
  type SessionHitGroup,
  type SessionIdMatch,
  type SessionSearch,
} from '@/lib/sessionSearch'
import { moveCursor, type CursorKey } from '@/lib/listCursor'
import { isImeKey } from '@/lib/imeKey'
import { engineLabel } from '@/lib/skillRows'
import { logNavError } from '@/lib/globalErrors'

defineOptions({ name: 'SessionSearchView' })

const { t } = useI18n()
const router = useRouter()
const route = useRoute()
const projects = useProjectsStore()

const { typed: query, applied, flush } = useDebouncedSearch()
const boxEl = ref<HTMLElement | null>(null)
const resultsEl = ref<HTMLElement | null>(null)
/** '' = every project. */
const projectFilter = ref('')
const projectOptions = computed(() => [
  { value: '', label: t('sessionSearch.allProjects') },
  ...projects.projects.map((p) => ({ value: p.id, label: p.name })),
])

const groups = shallowRef<SessionHitGroup[]>([])
const idMatches = shallowRef<SessionIdMatch[]>([])
const hitCount = ref(0)
const truncated = ref(false)
const searching = ref(false)
const error = ref<string | null>(null)
/** The query the results on screen answer, for the highlight and the links. */
const searched = ref('')

// Keyboard cursor over every row in on-screen order, id matches first (-1 = none, focus in the box).
const cursor = ref(-1)
const flat = computed(() => searchRows(idMatches.value, groups.value))
// Flat index of each group's first hit, so a hit's cursor index is start + its position.
const groupStarts = computed(() => {
  let n = idMatches.value.length
  return groups.value.map((g) => {
    const start = n
    n += g.hits.length
    return start
  })
})
watch([groups, idMatches], () => {
  cursor.value = -1
})

// Bumped by every search, so a slower stale answer is dropped.
let seq = 0

async function runSearch() {
  const q = applied.value.trim()
  const mine = ++seq
  if (!q) {
    groups.value = []
    idMatches.value = []
    hitCount.value = 0
    truncated.value = false
    searching.value = false
    error.value = null
    searched.value = ''
    return
  }
  searching.value = true
  try {
    const r = await invoke<SessionSearch>(CMD_SEARCH_SESSIONS, {
      query: q,
      projectId: projectFilter.value || null,
    })
    if (mine !== seq) return
    groups.value = groupSessionHits(r.hits)
    idMatches.value = r.id_matches
    hitCount.value = r.hits.length
    truncated.value = r.truncated
    error.value = null
  } catch (e) {
    if (mine !== seq) return
    groups.value = []
    idMatches.value = []
    hitCount.value = 0
    truncated.value = false
    error.value = errorText(e, t)
  }
  searched.value = q
  searching.value = false
}

watch([applied, projectFilter], () => void runSearch())

function focusBox() {
  void nextTick(() => boxEl.value?.querySelector('input')?.focus())
}

// The screen stays mounted when left, so `route` keeps changing underneath it:
// only this screen's own URL counts.
function routeQueryText(): string {
  const q = route.path === '/search' ? route.query.q : undefined
  return typeof q === 'string' ? q.trim() : ''
}
function applyRouteQuery(q: string) {
  if (!q) return
  // Text from the URL searches at once; the same text again still refreshes.
  const before = applied.value
  query.value = q
  flush()
  if (applied.value === before) void runSearch()
  focusBox()
}
applyRouteQuery(routeQueryText())
watch(routeQueryText, applyRouteQuery)
onActivated(focusBox)

if (projects.projects.length === 0) projects.fetchProjects().catch(() => {})
useActivatedRefresh(() => {
  projects.fetchProjects().catch(() => {})
  if (applied.value.trim()) return runSearch()
})

function onResultKey(e: KeyboardEvent) {
  if (isImeKey(e)) return // let the input method confirm its text
  if ((e.key === 'ArrowUp' || e.key === 'ArrowDown') && flat.value.length > 0) {
    e.preventDefault()
    cursor.value = moveCursor(cursor.value, flat.value.length, e.key as CursorKey)
    if (cursor.value < 0) focusBox()
    void nextTick(() => {
      const el = resultsEl.value?.querySelector<HTMLElement>(`[data-hit="${cursor.value}"]`)
      el?.scrollIntoView({ block: 'nearest' })
      if (e.target instanceof HTMLButtonElement) el?.focus()
    })
  } else if (e.key === 'Enter' && (cursor.value < 0 || query.value.trim() !== applied.value.trim()) && !(e.target instanceof HTMLButtonElement)) {
    // New text typed since the hits came in: search it rather than open a stale hit.
    e.preventDefault()
    if (!e.repeat) flush()
  } else if (e.key === 'Enter' && cursor.value >= 0 && !(e.target instanceof HTMLButtonElement)) {
    const row = flat.value[cursor.value]
    if (!row) return
    e.preventDefault()
    if (row.kind === 'id') openRun(idMatches.value[row.index])
    else openHit(groups.value[row.groupIndex], row.offset)
  }
}

function runLabel(title: string | null, runType: string): string {
  if (title?.trim()) return title.trim()
  if (runType === 'session') return t('run.labelSession')
  return runType === 'analyze_issue' ? t('run.labelIssue') : t('run.labelPr')
}

function openRun(m: SessionIdMatch) {
  router.push({ name: 'project-run-detail', params: { projectId: m.project_id, runId: m.run_id } }).catch((err) => logNavError('sessionSearch.openRun', err))
}

function openHit(g: SessionHitGroup, offset: number) {
  router
    .push({
      name: 'project-run-detail',
      params: { projectId: g.projectId, runId: g.runId },
      query: hitRouteQuery({ offset, find: searched.value }),
    })
    .catch((err) => logNavError('sessionSearch.openHit', err))
}
</script>

<template>
  <div class="flex flex-col h-full">
    <PageHeader :title="t('sessionSearch.title')" :count="searched ? distinctRunCount(idMatches, groups) : null" />

    <div class="flex-1 overflow-auto p-6">
      <div class="max-w-4xl space-y-4">
        <div class="flex items-center gap-2">
          <div ref="boxEl" class="relative flex-1 min-w-0">
            <Search class="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground" />
            <Input
              v-model="query"
              autofocus
              :placeholder="t('sessionSearch.placeholder')"
              :aria-label="t('sessionSearch.placeholder')"
              size="md"
              leading-icon
              trailing-action
              @keydown.esc="!isImeKey($event) && (query = '')"
              @keydown="onResultKey"
            />
            <Button
              v-if="query"
              variant="ghost"
              size="icon-xs"
              class="absolute right-1 top-1/2 -translate-y-1/2"
              :title="t('run.clearSearch')"
              :aria-label="t('run.clearSearch')"
              @click="query = ''"
            >
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
          <AppSelect v-model="projectFilter" size="md" :options="projectOptions" :aria-label="t('item.fieldProject')" class="w-40 shrink-0" />
        </div>

        <Banner v-if="error" tone="destructive">{{ error }}</Banner>

        <p v-else-if="!searched" class="text-xs text-muted-foreground">
          {{ searching ? t('sessionSearch.searching') : t('sessionSearch.hint') }}
        </p>

        <p v-else-if="groups.length === 0 && idMatches.length === 0" class="text-xs text-muted-foreground">
          {{ searching ? t('sessionSearch.searching') : t('sessionSearch.noMatches', { query: searched }) }}
        </p>

        <div v-else ref="resultsEl" class="space-y-4" @keydown="onResultKey">
          <div v-if="idMatches.length > 0" class="rounded-card border border-border bg-card" :class="searching && 'opacity-60'">
            <div class="flex items-center h-10 border-b border-border px-3 py-1.5 text-xs font-semibold">
              {{ t('sessionSearch.idMatches') }}
            </div>
            <div class="px-1.5 py-1">
              <button
                v-for="(m, mi) in idMatches"
                :key="m.run_id"
                type="button"
                :data-hit="mi"
                class="w-full rounded-sm px-2 py-1.5 text-left text-xs text-foreground transition-colors hover:bg-accent/60 hover:text-foreground cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
                :class="mi === cursor && 'ring-2 ring-ring ring-inset bg-accent/60 text-foreground'"
                :title="t('sessionSearch.openSession')"
                @click="openRun(m)"
              >
                <span class="flex items-center gap-2">
                  <span class="min-w-0 truncate font-semibold">{{ runLabel(m.title, m.run_type) }}</span>
                  <span class="ml-auto shrink-0 truncate text-2xs text-muted-foreground">{{ m.project_name }}</span>
                  <Badge size="xs" class="shrink-0">{{ engineLabel(m.engine) }}</Badge>
                  <span class="shrink-0 text-2xs tabular-nums text-muted-foreground" :title="formatRunTimestamp(m.activity_at)">
                    {{ relativeAge(m.activity_at, t('run.relNow')) }}
                  </span>
                </span>
                <span class="mt-0.5 flex items-center gap-2 text-2xs text-muted-foreground">
                  <span class="min-w-0 truncate font-mono"><mark class="rounded-sm bg-primary/25 text-foreground">{{ m.matched_id.slice(0, m.prefix_len) }}</mark>{{ m.matched_id.slice(m.prefix_len) }}</span>
                  <Badge v-if="m.via_side_chat" size="xs" class="shrink-0">{{ t('sessionSearch.viaSideChat') }}</Badge>
                </span>
              </button>
            </div>
          </div>
          <p v-if="truncated" class="text-xs text-muted-foreground">
            {{ t('sessionSearch.truncated', { count: hitCount }) }}
          </p>
          <div
            v-for="(g, gi) in groups"
            :key="g.runId"
            class="rounded-card border border-border bg-card"
            :class="searching && 'opacity-60'"
          >
            <div class="flex items-center gap-2 h-10 border-b border-border px-3 py-1.5 text-xs">
              <span class="min-w-0 truncate font-semibold" :title="runLabel(g.title, g.runType)">{{ runLabel(g.title, g.runType) }}</span>
              <span class="shrink-0 text-2xs text-muted-foreground">({{ g.hits.length }})</span>
              <span class="ml-auto shrink-0 truncate text-2xs text-muted-foreground">{{ g.projectName }}</span>
              <Badge size="xs" class="shrink-0">{{ engineLabel(g.engine) }}</Badge>
              <span class="shrink-0 text-2xs tabular-nums text-muted-foreground" :title="formatRunTimestamp(g.activityAt)">
                {{ relativeAge(g.activityAt, t('run.relNow')) }}
              </span>
            </div>
            <div class="px-1.5 py-1">
              <button
                v-for="(hit, hi) in g.hits"
                :key="hit.offset"
                type="button"
                :data-hit="groupStarts[gi] + hi"
                class="w-full rounded-sm px-2 py-1.5 text-left text-xs text-foreground break-words line-clamp-2 transition-colors hover:bg-accent/60 hover:text-foreground cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
                :class="groupStarts[gi] + hi === cursor && 'ring-2 ring-ring ring-inset bg-accent/60 text-foreground'"
                :title="t('sessionSearch.openHit')"
                @click="openHit(g, hit.offset)"
              >
                <template v-for="(part, i) in snippetParts(hit.snippet, searched)" :key="i">
                  <mark v-if="part.match" class="rounded-sm bg-primary/25 text-foreground">{{ part.text }}</mark>
                  <template v-else>{{ part.text }}</template>
                </template>
              </button>
            </div>
          </div>
          <p class="text-2xs text-muted-foreground">{{ t('sessionSearch.keysHint') }}</p>
        </div>
      </div>
    </div>
  </div>
</template>
