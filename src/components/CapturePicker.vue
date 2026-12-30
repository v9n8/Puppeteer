<script setup lang="ts">
// "Insert a note" picker for the chat composer, built on DropdownMenu.
// Picking a note does NOT paste its content: it emits a one-line reference —
// `[Note] <title> (id: …)` — and the AI resolves the id through the puppeteer
// MCP tools when it needs more.
//
// The host inserts the emitted text at the caret (own line, focus, never
// sends). The picked item is also reported
// (`picked`) so the host can link it to its session.
//
// With Notes off, no picker. Rows: the run's project first, then the rest;
// newest first. The search box filters title / note body; ↑ ↓ move, Enter inserts.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Inbox, Search, StickyNote } from 'lucide-vue-next'
import { Button, DropdownLabel, DropdownMenu } from '@/components/ui'
import { linkReference, type LinkTarget } from '@/lib/sessionLinks'
import { firstLine, relativeAge } from '@/lib/itemText'
import { useNotesStore, type Note } from '@/stores/notes'
import { useFeaturesStore } from '@/stores/features'

const props = defineProps<{
  /** The run's project: its items are listed first. */
  projectId?: string | null
  disabled?: boolean
}>()

const emit = defineEmits<{
  /** The reference text to insert into the composer. */
  insert: [text: string]
  /** The picked item (after `insert`). */
  picked: [target: LinkTarget]
}>()

/** One row; `reference` is what gets inserted. */
interface PickItem {
  key: string
  /** The note id. */
  id: string
  title: string
  meta: string
  projectId: string | null
  /** ISO time the "newest first" order uses. */
  sortAt: string
  /** Lower-cased text the search box matches. */
  hay: string
  /** Inserted as-is. */
  reference: string
}

const { t } = useI18n()
const notes = useNotesStore()
const features = useFeaturesStore()

/** Notes off: no picker, no fetch. */
const notesOn = computed(() => features.allows('capture.note'))

const query = ref('')
const active = ref(0)
const searchEl = ref<HTMLInputElement | null>(null)
const rowEls = ref<HTMLButtonElement[]>([])

// ── Rows ────────────────────────────────────────────────────────────────────

function noteItem(n: Note): PickItem {
  const title = n.title.trim() || firstLine(n.content) || t('item.untitled')
  // The body's first line as the source line, unless it already is the title.
  const preview = n.title.trim() ? firstLine(n.content) : ''
  return {
    key: `note:${n.id}`,
    id: n.id,
    title,
    meta: [preview, relativeAge(n.updated_at)].filter(Boolean).join(' · '),
    projectId: n.project_id,
    sortAt: n.updated_at,
    hay: `${n.title}\n${n.content}`.toLowerCase(),
    reference: reference('note', n.id, title),
  }
}

/** The one-line reference the AI gets: kind, title, id. */
const reference = linkReference

// ── Filtering / grouping ────────────────────────────────────────────────────

/** Every note, before the search: what "nothing here yet" is judged on. */
const allItems = computed<PickItem[]>(() => (notesOn.value ? notes.notes.map(noteItem) : []))

const filtered = computed(() => {
  const q = query.value.trim().toLowerCase()
  return q ? allItems.value.filter((it) => it.hay.includes(q)) : allItems.value
})

const byNewest = (a: PickItem, b: PickItem) => b.sortAt.localeCompare(a.sortAt)

/** "This project" first (only when the run has one), then everything else. */
const groups = computed(() => {
  const pid = props.projectId || null
  const mine = pid ? filtered.value.filter((it) => it.projectId === pid).sort(byNewest) : []
  const rest = filtered.value.filter((it) => !pid || it.projectId !== pid).sort(byNewest)
  const out: { key: string; label: string | null; items: PickItem[] }[] = []
  if (mine.length) out.push({ key: 'mine', label: t('capture.picker.thisProject'), items: mine })
  if (rest.length) {
    out.push({
      key: 'rest',
      // A heading only helps when there are two groups to tell apart.
      label: mine.length ? t('capture.picker.otherProjects') : null,
      items: rest,
    })
  }
  return out
})

/** Flat order of the rendered rows, for keyboard navigation. */
const flat = computed(() => groups.value.flatMap((g) => g.items))

function pick(it: PickItem) {
  emit('insert', it.reference)
  emit('picked', { kind: 'note', id: it.id })
}

function refresh() {
  if (notesOn.value) void notes.fetchNotes()
}

function onOpenChange(value: boolean) {
  if (!value) return
  query.value = ''
  active.value = 0
  refresh()
  nextTick(() => searchEl.value?.focus())
}

// Rows are clicked programmatically on Enter so the DropdownMenu's own
// click-to-close runs exactly as for a mouse pick.
function onSearchKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  const n = flat.value.length
  if (e.key === 'ArrowDown' && n) {
    e.preventDefault()
    active.value = (active.value + 1) % n
  } else if (e.key === 'ArrowUp' && n) {
    e.preventDefault()
    active.value = (active.value - 1 + n) % n
  } else if (e.key === 'Enter' && n) {
    e.preventDefault()
    rowEls.value[active.value]?.click()
  }
}

watch(query, () => {
  active.value = 0
})
watch(active, (i) => {
  rowEls.value[i]?.scrollIntoView({ block: 'nearest' })
})
</script>

<template>
  <DropdownMenu v-if="notesOn" align="left" class="shrink-0" @update:open="onOpenChange">
    <template #trigger>
      <Button
        variant="ghost"
        size="icon"
        class="shrink-0"
        :disabled="disabled"
        :title="t('capture.picker.title')"
        :aria-label="t('capture.picker.title')"
      >
        <Inbox class="h-3.5 w-3.5" />
      </Button>
    </template>

    <div class="w-[22rem]">
      <!-- Search. Clicks stop here so they don't close the menu. -->
      <div class="mb-1 space-y-1" @click.stop>
        <div class="relative">
          <Search
            class="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <input
            ref="searchEl"
            v-model="query"
            type="text"
            class="h-8 w-full rounded border border-border bg-background pl-7 pr-2 text-xs text-foreground outline-none focus:ring-1 focus:ring-ring"
            :placeholder="t('capture.picker.search')"
            :aria-label="t('capture.picker.search')"
            @keydown="onSearchKeydown"
          >
        </div>
      </div>

      <div class="max-h-72 overflow-y-auto">
        <p
          v-if="allItems.length === 0"
          class="px-2.5 py-4 text-center text-2xs text-muted-foreground"
          @click.stop
        >
          {{ t('item.emptyNote') }}
        </p>
        <p
          v-else-if="flat.length === 0"
          class="px-2.5 py-4 text-center text-2xs text-muted-foreground"
          @click.stop
        >
          {{ t('item.noResults') }}
        </p>
        <template v-for="group in groups" v-else :key="group.key">
          <DropdownLabel
            v-if="group.label"
            class="px-2.5 pb-0.5 pt-1.5"
            @click.stop
          >
            {{ group.label }}
          </DropdownLabel>
          <button
            v-for="it in group.items"
            :key="it.key"
            :ref="(el) => { if (el) rowEls[flat.indexOf(it)] = el as HTMLButtonElement }"
            type="button"
            class="flex w-full cursor-pointer items-start gap-2 rounded py-1.5 text-left transition-colors"
            :class="[group.label ? 'pl-5 pr-2.5' : 'px-2.5', flat[active] === it ? 'bg-accent' : 'hover:bg-accent']"
            @mouseenter="active = flat.indexOf(it)"
            @click="pick(it)"
          >
            <StickyNote class="mt-0.5 h-3.5 w-3.5 shrink-0 text-muted-foreground" />
            <span class="block min-w-0 flex-1">
              <span class="block w-full truncate text-sm text-popover-foreground">{{ it.title }}</span>
              <span class="block w-full truncate text-2xs text-muted-foreground">{{ it.meta }}</span>
            </span>
          </button>
        </template>
      </div>
    </div>
  </DropdownMenu>
</template>
