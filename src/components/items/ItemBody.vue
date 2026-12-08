<script setup lang="ts">
// Body of the Notes window's detail pane: the note as it reads (its markdown)
// or, while `editing`, its inline editor — title + body — plus the save itself.
// The project lives in ItemFields above this body.
//
// ⌘/Ctrl+Enter saves, Esc cancels (both only inside the fields). The host
// drives it through `editing` and the exposed `save()` / `reset()` / `focus()`.
//
// Markdown links never navigate the webview: URLs go to the OS browser; a
// relative link is a file in the item's project, opened in the app's own file
// viewer window.
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { openUrl } from '@tauri-apps/plugin-opener'
import { InfoTip, Input, Textarea } from '@/components/ui'
import { openFileWindow } from '@/lib/fileWindow'
import { useMarkdown } from '@/lib/markdown'
import { useToast } from '@/composables/useToast'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import { SCREEN_SELECTION } from '@/lib/selectionScreens'
import { useNotesStore, type Note } from '@/stores/notes'
import { useProjectsStore } from '@/stores/projects'

const props = defineProps<{
  item: Note
  /** false renders the item as it reads; true renders the fields. */
  editing: boolean
}>()

const emit = defineEmits<{
  /** Written to the DB; the host leaves editing and broadcasts. */
  saved: []
  /** Esc inside the fields. */
  cancel: []
}>()

const { t } = useI18n()
const { toast } = useToast()
const notes = useNotesStore()
const projects = useProjectsStore()
const { renderText, loadMarkdown } = useMarkdown()

// What is stored — the yardstick for `dirty` and `reset`.
const storedTitle = computed(() => props.item.title)
const storedContent = computed(() => props.item.content)

// Selected text of the item as it reads can be translated, or copied as
// markdown mapped back onto what is stored.
const readEl = ref<HTMLElement | null>(null)
useSelectionSurface({ el: readEl, allow: SCREEN_SELECTION.item, markdownSource: () => [storedContent.value] })

// Draft fields: the note's title and body.
const title = ref('')
const content = ref('')
const saving = ref(false)
const titleRef = ref<InstanceType<typeof Input> | null>(null)
const contentRef = ref<InstanceType<typeof Textarea> | null>(null)

const dirty = computed(
  () => title.value !== storedTitle.value || content.value !== storedContent.value,
)

// A note may lose its title or its body, but not both.
const canSave = computed(() => !!(title.value.trim() || content.value.trim()))

/** Reload the fields from what is stored, dropping unsaved edits. */
function reset() {
  title.value = storedTitle.value
  content.value = storedContent.value
}

function focus() {
  nextTick(() => {
    // With a title already there, the body is where the user wants to land.
    const el = !title.value ? titleRef.value?.$el : contentRef.value?.$el
    ;(el as HTMLElement | undefined)?.focus()
  })
}

async function save() {
  if (!canSave.value || saving.value) return
  if (!dirty.value) {
    emit('saved')
    return
  }
  saving.value = true
  // The store swallows write errors (rolled back + `error` set): clear it first
  // so a failed save keeps the fields open instead of dropping the draft.
  notes.error = null
  try {
    await notes.update(props.item.id, title.value, content.value)
    if (notes.error) {
      toast.error(t('item.saveFailed', { error: notes.error }))
      return
    }
    emit('saved')
  } finally {
    saving.value = false
  }
}

function onKeydown(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229) return
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
    e.preventDefault()
    void save()
  } else if (e.key === 'Escape') {
    e.preventDefault()
    emit('cancel')
  }
}

const projectPath = computed(
  () => projects.projects.find((p) => p.id === props.item.project_id)?.path ?? null,
)

async function onViewClick(e: MouseEvent) {
  const anchor = (e.target as HTMLElement).closest('a') as HTMLAnchorElement | null
  if (!anchor) return
  e.preventDefault()
  const href = anchor.getAttribute('href') ?? ''
  if (!href) return
  if (/^(https?:|mailto:)/i.test(href)) {
    openUrl(href).catch(() => {
      /* opener unavailable */
    })
    return
  }
  // A file path: strip any #fragment, decode %-escapes, then resolve against the
  // project root unless it is already absolute.
  let rel = href.replace(/#.*$/, '')
  try {
    rel = decodeURIComponent(rel)
  } catch {
    /* keep raw on malformed escapes */
  }
  if (!rel) return
  let root = projectPath.value
  if (!root) {
    await projects.fetchProjects()
    root = projectPath.value
  }
  if (!root) {
    toast.error(t('item.noProjectPath'))
    return
  }
  const abs = rel.startsWith('/') ? rel : `${root.replace(/\/$/, '')}/${rel}`
  try {
    await openFileWindow(root, abs)
  } catch (err) {
    toast.error(t('item.openFileFailed', { path: abs, error: String(err) }))
  }
}

// Another item starts clean; entering the fields starts from what is stored.
watch(() => props.item.id, reset, { immediate: true })
watch(
  () => props.editing,
  (on) => {
    if (on) {
      reset()
      focus()
    }
  },
)

onMounted(loadMarkdown)

/** The unsaved fields as markdown (a note's title as its heading). */
function draftText(): string {
  return title.value.trim() ? `# ${title.value.trim()}\n\n${content.value}` : content.value
}

defineExpose({ canSave, dirty, saving, save, reset, focus, draftText })
</script>

<template>
  <!-- Editing: the fields fill the pane. -->
  <div v-if="editing" class="flex min-h-0 flex-1 flex-col px-5 py-4" @keydown="onKeydown">
    <Input
      ref="titleRef"
      v-model="title"
      class="mb-2 shrink-0 font-medium"
      :placeholder="t('item.titlePlaceholder')"
    />
    <Textarea
      ref="contentRef"
      v-model="content"
      class="min-h-[8rem] flex-1 resize-none font-mono leading-relaxed"
      :placeholder="t('item.notePlaceholder')"
    />
    <div class="mt-2 flex shrink-0 justify-end">
      <InfoTip :text="t('item.hint', { save: '⌘/Ctrl+Enter', esc: 'Esc' })" />
    </div>
  </div>

  <!-- Reading: the markdown. -->
  <div v-else class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
    <div
      v-if="storedContent.trim()"
      ref="readEl"
      class="markdown-output text-sm"
      @click="onViewClick"
      v-html="renderText(storedContent)"
    />
    <p v-else class="text-sm italic text-muted-foreground">{{ t('item.empty') }}</p>
  </div>
</template>
