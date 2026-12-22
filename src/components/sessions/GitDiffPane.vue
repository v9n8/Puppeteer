<script setup lang="ts">
// Body of the Changed files tab for a git source (Uncommitted / Branch /
// Commit): base or commit choice, find in diff, the file list with status and
// +/−, and the selected file's patch. Only the selected file is rendered, so a
// 1 MiB patch never becomes one huge DOM. Find runs here only: it filters the
// list by file name (files with a content match stay listed) and steps through
// the matching lines of every listed file, in list order, wrapping at the end.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { AlertTriangle, ChevronDown, ChevronUp } from 'lucide-vue-next'
import { AppSelect, Banner, Button, Input } from '@/components/ui'
import { compactSpan } from '@/lib/runDisplay'
import { filterFiles, findHits, statusKey, stepHit, type GitChangedFile } from '@/lib/gitPatch'
import PatchView from './PatchView.vue'
import { useDiffComments } from './useDiffComments'
import type { GitDiffState } from './useGitDiff'

const props = defineProps<{ git: GitDiffState }>()

const { t } = useI18n()

const query = ref('')
const hitIndex = ref(-1)
const selectedPath = ref<string | null>(null)
const listEl = ref<HTMLElement | null>(null)
const patchEl = ref<HTMLElement | null>(null)
// Git line numbers are lines of the real files, so quotes keep them.
const { commentOnLine } = useDiffComments({ el: patchEl, realLines: true })

const files = computed<GitChangedFile[]>(() => props.git.diff?.files ?? [])
const hits = computed(() => findHits(files.value, props.git.parsed, query.value))
const shown = computed(() => filterFiles(files.value, query.value, new Set(hits.value.map((h) => h.path))))
const current = computed(() => hits.value[hitIndex.value] ?? null)

const needsHead = computed(() => props.git.source !== 'uncommitted' && props.git.info?.has_head === false)
const noBase = computed(() => props.git.source === 'branch' && !(props.git.base ?? props.git.info?.default_base))

const baseOptions = computed(() => (props.git.info?.branches ?? []).map((b) => ({ value: b, label: b })))
const baseValue = computed({
  get: () => props.git.base ?? props.git.info?.default_base ?? '',
  set: (v: string) => props.git.setBase(v || null),
})
const commitOptions = computed(() => props.git.commits.map((c) => ({
  value: c.sha,
  label: `${c.short} · ${c.subject}`,
  description: `${c.author} · ${compactSpan(Date.now() - c.time * 1000, t('run.relNow'))}`,
})))
const commitValue = computed({
  get: () => props.git.sha ?? '',
  set: (v: string) => props.git.setSha(v || null),
})

// First listed file selected by default; one that left the list is replaced.
watch(shown, (list) => {
  if (!list.some((f) => f.path === selectedPath.value)) selectedPath.value = list[0]?.path ?? null
}, { immediate: true })
watch(query, () => { hitIndex.value = -1 })
watch(() => props.git.diff, () => { hitIndex.value = -1 })

const selected = computed(() => files.value.find((f) => f.path === selectedPath.value) ?? null)
const selectedPatch = computed(() => (selected.value ? props.git.parsed.get(selected.value.path) ?? null : null))

function step(dir: 1 | -1) {
  const n = hits.value.length
  hitIndex.value = stepHit(hitIndex.value, n, dir)
  const hit = hits.value[hitIndex.value]
  if (!hit) return
  selectedPath.value = hit.path
  void nextTick(() => {
    patchEl.value?.querySelector<HTMLElement>(`[data-hit="${hit.hunk}-${hit.line}"]`)?.scrollIntoView({ block: 'center' })
    listEl.value?.querySelector<HTMLElement>(`[data-path="${CSS.escape(hit.path)}"]`)?.scrollIntoView({ block: 'nearest' })
  })
}

function onFindKey(e: KeyboardEvent) {
  if (e.key !== 'Enter' || e.isComposing) return
  e.preventDefault()
  step(e.shiftKey ? -1 : 1)
}

function onListKey(e: KeyboardEvent) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
  e.preventDefault()
  const list = shown.value
  if (!list.length) return
  const i = list.findIndex((f) => f.path === selectedPath.value)
  const next = Math.min(list.length - 1, Math.max(0, i + (e.key === 'ArrowDown' ? 1 : -1)))
  selectedPath.value = list[next].path
  const el = (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-path="${CSS.escape(list[next].path)}"]`)
  el?.scrollIntoView({ block: 'nearest' })
}

// "k / n" once a hit is shown; before the first step only how many there are.
const counter = computed(() => {
  const n = hits.value.length
  if (!n) return t('run.changedFiles.findNone')
  if (hitIndex.value < 0) return t('run.changedFiles.findMatches', { n }, n)
  return t('run.changedFiles.findCount', { k: hitIndex.value + 1, n })
})

/** The hit being shown, when it is in the selected file. */
const currentInSelected = computed(() => (current.value && current.value.path === selectedPath.value ? current.value : null))
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div class="flex shrink-0 flex-wrap items-center gap-2 border-b border-border px-3 py-1.5">
      <AppSelect
        v-if="git.source === 'branch' && !needsHead"
        v-model="baseValue"
        :options="baseOptions"
        :placeholder="t('run.changedFiles.baseNone')"
        :aria-label="t('run.changedFiles.base')"
        size="xs"
        class="w-48"
      />
      <AppSelect
        v-else-if="git.source === 'commit' && !needsHead"
        v-model="commitValue"
        :options="commitOptions"
        :placeholder="t('run.changedFiles.noCommits')"
        :aria-label="t('run.changedFiles.commit')"
        size="xs"
        class="w-72"
      />
      <div class="ml-auto flex items-center gap-1">
        <Input
          v-model="query"
          size="sm"
          class="w-48"
          :placeholder="t('run.changedFiles.find')"
          :aria-label="t('run.changedFiles.find')"
          @keydown="onFindKey"
        />
        <span class="min-w-12 text-center text-2xs tabular-nums text-muted-foreground" aria-live="polite">
          <template v-if="query.trim()">{{ counter }}</template>
        </span>
        <Button variant="ghost" size="icon-sm" :disabled="!hits.length" :title="t('run.changedFiles.findPrev')" :aria-label="t('run.changedFiles.findPrev')" @click="step(-1)">
          <ChevronUp class="h-4 w-4" aria-hidden="true" />
        </Button>
        <Button variant="ghost" size="icon-sm" :disabled="!hits.length" :title="t('run.changedFiles.findNext')" :aria-label="t('run.changedFiles.findNext')" @click="step(1)">
          <ChevronDown class="h-4 w-4" aria-hidden="true" />
        </Button>
      </div>
    </div>

    <div v-if="git.error" role="alert" class="flex shrink-0 items-center gap-2 border-b border-border bg-destructive/10 px-3 py-2 text-xs text-destructive">
      <AlertTriangle class="h-4 w-4 shrink-0" aria-hidden="true" />
      <span class="min-w-0 flex-1 truncate" :title="git.error">{{ t('run.changedFiles.error') }} {{ git.error }}</span>
      <Button variant="ghost" size="sm" class="shrink-0" @click="git.reload">{{ t('run.changedFiles.retry') }}</Button>
    </div>
    <Banner v-if="git.diff?.truncated" class="m-3 mb-0 shrink-0">{{ t('run.changedFiles.truncated') }}</Banner>

    <div v-if="needsHead" class="flex flex-1 items-center justify-center p-6 text-sm text-muted-foreground">
      {{ t('run.changedFiles.noHead') }}
    </div>
    <div v-else-if="noBase" class="flex flex-1 items-center justify-center p-6 text-sm text-muted-foreground">
      {{ t('run.changedFiles.baseNone') }}
    </div>
    <div v-else-if="!shown.length" class="flex flex-1 items-center justify-center p-6 text-sm text-muted-foreground">
      {{ git.loading ? t('common.loading') : files.length ? t('run.changedFiles.findNone') : git.diff ? t('run.changedFiles.gitEmpty') : '' }}
    </div>

    <div v-else class="flex min-h-0 flex-1">
      <ul
        ref="listEl"
        role="listbox"
        tabindex="0"
        :aria-label="t('run.changedFiles.gitTitle', { n: files.length })"
        class="w-60 shrink-0 overflow-y-auto border-r border-border py-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring min-[1100px]:w-72"
        @keydown="onListKey"
      >
        <li v-for="f in shown" :key="f.path" role="option" :aria-selected="f.path === selectedPath">
          <button
            type="button"
            tabindex="-1"
            :data-path="f.path"
            :title="f.old_path ? `${f.old_path} → ${f.path}` : f.path"
            class="flex min-h-8 w-full items-center gap-2 px-3 py-1 text-left text-xs hover:bg-accent"
            :class="f.path === selectedPath ? 'bg-accent text-foreground' : 'text-foreground/80'"
            @click="selectedPath = f.path"
          >
            <span
              class="min-w-8 shrink-0 whitespace-nowrap text-2xs"
              :class="f.status === 'added' ? 'text-success' : f.status === 'deleted' ? 'text-destructive' : 'text-warning'"
            >{{ t(statusKey(f)) }}</span>
            <!-- rtl + isolate: the "…" cuts the start of a long path, and the end stays readable -->
            <span class="min-w-0 flex-1 truncate font-mono" style="direction: rtl; text-align: left"><bdi>{{ f.path }}</bdi></span>
            <span v-if="f.added !== null" class="shrink-0 font-mono text-2xs">
              <span v-if="f.added" class="text-emerald-600 dark:text-emerald-400/80">+{{ f.added }}</span>
              <span v-if="f.deleted" class="ml-1 text-red-600 dark:text-red-400/80">−{{ f.deleted }}</span>
            </span>
          </button>
        </li>
      </ul>

      <section v-if="selected" ref="patchEl" class="min-w-0 flex-1 overflow-y-auto">
        <div class="sticky top-0 z-10 flex items-center gap-2 border-b border-border bg-card px-3 py-1.5">
          <span class="min-w-0 flex-1 truncate font-mono text-xs text-foreground" :title="selected.path">
            <template v-if="selected.old_path">{{ selected.old_path }} → </template>{{ selected.path }}
          </span>
          <span v-if="selected.added !== null" class="shrink-0 font-mono text-2xs">
            <span class="text-emerald-600 dark:text-emerald-400/80">+{{ selected.added }}</span>
            <span class="ml-1 text-red-600 dark:text-red-400/80">−{{ selected.deleted }}</span>
          </span>
        </div>
        <div class="p-3">
          <PatchView v-if="selectedPatch" :file="selectedPatch" :current="currentInSelected" commentable @comment="commentOnLine" />
          <p v-else class="rounded-md border border-border px-3 py-2 text-xs text-muted-foreground">
            {{ t(git.diff?.truncated ? 'run.changedFiles.truncatedFile' : 'run.changedFiles.noTextChange') }}
          </p>
        </div>
      </section>
    </div>
  </div>
</template>
