<script setup lang="ts">
// Right pane of the Library (UX-54): one file on disk, as a Preview or in the
// Editor. A save sends back the hash the file was read with, so a change made
// elsewhere since (Claude Code, an editor, git) is never overwritten silently.
// The host keys this pane by the library and the item's path and asks `dirty`
// before leaving; every read and save names that library (`location`).
// A library's memory file (`memory`, UX-55) goes through memory_* instead: it
// may not exist yet, so it opens as an empty editor and a save creates it; it
// is neither deleted nor duplicated here. When both engines' memory files are
// one file, only its owner saves: the other row is read-only (`alias_of`).
// A Codex agent is TOML: its preview shows the file as is.
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { backendErrorText } from '@/lib/backendError'
import { modKey } from '@/lib/platformLabels'
import { CopyPlus, Eye, Link2, Pencil, Trash2 } from 'lucide-vue-next'
import { Badge, Banner, Button, SegmentedControl } from '@/components/ui'
import SkillEditor from '@/components/SkillEditor.vue'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import SyncDiffModal, { type SyncDiffSide } from '@/components/SyncDiffModal.vue'
import { openUrl } from '@tauri-apps/plugin-opener'
import { invoke } from '@/lib/tauri'
import { useMarkdown } from '@/lib/markdown'
import { noteLinkTarget } from '@/lib/noteLinks'
import { vMermaid } from '@/lib/mermaid'
import { vCopyCode } from '@/lib/copyCode'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { useIsDark } from '@/composables/useIsDark'
import {
  CMD_LIBRARY_READ, CMD_LIBRARY_WRITE, isLibraryConflict, locationArgs, tomlFence, type DiskFile, type DiskItem, type LibraryLocation,
} from '@/lib/libraryDisk'
import {
  CMD_MEMORY_READ, CMD_MEMORY_WRITE, isMemoryConflict, type MemoryFile, type MemoryTarget,
} from '@/lib/memoryFiles'

const props = defineProps<{
  item: DiskItem
  /** The library the item was listed in. */
  location: LibraryLocation
  /** Set for a memory row: the file it reads and writes through memory_*. */
  memory?: MemoryTarget | null
  /** Project tab only: Global has nowhere to duplicate to. */
  canDuplicate: boolean
  deleting: boolean
  duplicating: boolean
  /** Just created: open in the Editor (not remembered as the preferred mode). */
  editOnOpen?: boolean
}>()

const emit = defineEmits<{
  saved: [file: DiskFile | MemoryFile]
  delete: []
  duplicate: []
}>()

const { t } = useI18n()
const mod = modKey()
const isDark = useIsDark()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const { renderText, loadMarkdown } = useMarkdown()

const file = ref<DiskFile | MemoryFile | null>(null)
const content = ref('')
const loading = ref(false)
const loadError = ref<string | null>(null)
const saving = ref(false)
const conflict = ref(false)

const dirty = computed(() => !!file.value && content.value !== file.value.content)
/** Memory: the other engine's file is this one's owner. */
const aliasOf = computed(() => (file.value && 'alias_of' in file.value ? (file.value.alias_of ?? null) : null))
/** Memory: a link into another project's or engine's library, edited there. */
const linkedInto = computed(() => (file.value && 'linked_into' in file.value ? (file.value.linked_into ?? null) : null))
/** Memory read-only here: edited through its owner or its own library. */
const executionRule = computed(() => props.item.engine === 'codex' && props.item.kind === 'rule')
const readOnly = computed(() => !!aliasOf.value || !!linkedInto.value || executionRule.value)
const sharedWith = computed(() => (file.value && 'shared_with' in file.value ? (file.value.shared_with ?? null) : null))
const canSave = computed(() => dirty.value && !saving.value && !readOnly.value)
const unreadable = computed(() => props.item.error ?? loadError.value)
const missing = computed(() => !!file.value && 'exists' in file.value && !file.value.exists)
const managedBlocks = computed(() => (file.value && 'managed_blocks' in file.value ? file.value.managed_blocks : []))

type Mode = 'preview' | 'edit'
const MODE_KEY = 'puppeteer.library.mode'
const mode = ref<Mode>(readMode())
const modeOptions = computed(() => [
  { value: 'preview' as const, label: t('library.preview'), icon: Eye },
  { value: 'edit' as const, label: t('library.editor'), icon: Pencil },
])

function readMode(): Mode {
  try {
    return localStorage.getItem(MODE_KEY) === 'edit' ? 'edit' : 'preview'
  } catch {
    return 'preview'
  }
}

function setMode(next: Mode) {
  mode.value = next
  try {
    localStorage.setItem(MODE_KEY, next)
  } catch {
    /* storage unavailable */
  }
}

const isToml = computed(() => props.item.path.endsWith('.toml'))
const previewHtml = computed(() => {
  if (mode.value !== 'preview' && !readOnly.value) return ''
  return renderText(isToml.value ? tomlFence(content.value) : content.value)
})

// A link in the rendered markdown never navigates the webview: a URL opens in the OS
// browser; this view opens no files, so any other href is just dropped.
function onMarkdownLinkClick(e: MouseEvent) {
  const anchor = (e.target as HTMLElement | null)?.closest('a')
  if (!anchor) return
  e.preventDefault()
  const target = noteLinkTarget(anchor.getAttribute('href') ?? '')
  if (target?.kind === 'url') openUrl(target.url).catch((err) => toastError(err, { summary: t('common.openLinkFailed') }))
}

function readFile(): Promise<DiskFile | MemoryFile> {
  return props.memory
    ? invoke<MemoryFile>(CMD_MEMORY_READ, { target: props.memory })
    : invoke<DiskFile>(CMD_LIBRARY_READ, { ...locationArgs(props.location), path: props.item.path })
}

async function load() {
  if (props.item.error) return
  loading.value = true
  conflict.value = false
  try {
    const read = await readFile()
    file.value = read
    content.value = read.content
    loadError.value = null
    // Nothing to preview yet: open the editor (not remembered as the preferred mode).
    if (missing.value || props.editOnOpen) mode.value = 'edit'
  } catch (e) {
    file.value = null
    loadError.value = backendErrorText(e, t)
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  void loadMarkdown()
  void load()
})

// A rescan found the file changed on disk: show it, unless edits would be lost.
watch(
  () => props.item.hash,
  (now) => {
    if (now && file.value && now !== file.value.hash && !dirty.value && !saving.value) void load()
  },
)

/** `expectedHash`: null = the memory file didn't exist. */
async function write(expectedHash: string | null) {
  saving.value = true
  try {
    const saved = props.memory
      ? await invoke<MemoryFile>(CMD_MEMORY_WRITE, { target: props.memory, content: content.value, expectedHash })
      : await invoke<DiskFile>(CMD_LIBRARY_WRITE, {
          ...locationArgs(props.location), path: props.item.path, content: content.value, expectedHash,
        })
    file.value = saved
    content.value = saved.content
    conflict.value = false
    toast.success(t('library.saved'))
    emit('saved', saved)
  } catch (e) {
    if (isLibraryConflict(e) || isMemoryConflict(e)) conflict.value = true
    else toastError(e, { summary: t('library.saveFailed') })
  } finally {
    saving.value = false
  }
}

function save() {
  if (canSave.value && file.value) void write(file.value.hash)
}

/** Keep this buffer over what changed on disk: save against the file as it is now. */
async function overwrite() {
  try {
    const current = await readFile()
    await write(current.hash)
  } catch (e) {
    toastError(e, { summary: t('library.saveFailed') })
  }
}

// --- View diff (V3-50): the file on disk now against this buffer, before choosing a side ---
const diffOpen = ref(false)
const diffLoading = ref(false)
const diskSide = ref<SyncDiffSide | null>(null)
const bufferSide = computed<SyncDiffSide>(() => ({
  label: t('library.diffBuffer'), path: props.item.path, content: content.value, error: null,
}))

async function openDiff() {
  diffOpen.value = true
  diffLoading.value = true
  const label = t('library.diffDisk')
  try {
    const current = await readFile()
    diskSide.value = { label, path: props.item.path, content: current.content, error: null }
  } catch (e) {
    diskSide.value = { label, path: props.item.path, content: null, error: backendErrorText(e, t) }
  } finally {
    diffLoading.value = false
  }
}

function reloadFromDiff() {
  diffOpen.value = false
  void load()
}

function overwriteFromDiff() {
  diffOpen.value = false
  void overwrite()
}

function onKeydown(e: KeyboardEvent) {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
    e.preventDefault()
    save()
  }
}

defineExpose({ dirty })
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col" @keydown="onKeydown">
    <DetailHeader :title="item.name">
      <template #meta>
        <span class="font-mono" :title="item.path">{{ item.path }}</span>
      </template>
      <template #actions>
        <Button size="sm" :disabled="!canSave" :title="t('library.saveHint', { mod })" @click="save">
          {{ saving ? t('library.saving') : t('common.save') }}
        </Button>
        <Button
          v-if="canDuplicate && !memory"
          variant="outline"
          size="sm"
          :disabled="duplicating || dirty || !!item.error"
          :title="dirty ? t('library.duplicateSaveFirst') : t('library.duplicateHint')"
          @click="emit('duplicate')"
        >
          <CopyPlus class="h-3.5 w-3.5" />
          {{ t('library.duplicate') }}
        </Button>
        <Button
          v-if="!memory && !executionRule"
          variant="destructive-ghost"
          size="icon"
          :disabled="deleting || !!item.error"
          :title="t('common.delete')"
          :aria-label="t('common.delete')"
          @click="emit('delete')"
        >
          <Trash2 class="h-3.5 w-3.5" />
        </Button>
      </template>
    </DetailHeader>

    <div class="flex shrink-0 items-center gap-2 border-b border-border/60 bg-muted/30 px-3 py-1">
      <div class="flex min-w-0 flex-1 items-center gap-1.5">
        <Badge size="xs" class="shrink-0">{{ t(`library.engine.${item.engine}`) }}</Badge>
        <Badge
          v-if="item.status !== 'file'"
          size="xs"
          :tone="item.status === 'puppeteer_link' ? 'warning' : 'neutral'"
          class="shrink-0"
          :title="t(`library.statusHint.${item.status}`)"
        >
          {{ t(`library.status.${item.status}`) }}
        </Badge>
        <span
          v-if="item.link_target"
          class="flex min-w-0 items-center gap-1 text-2xs text-muted-foreground"
          :title="item.link_target"
        >
          <Link2 class="h-3 w-3 shrink-0" />
          <span class="truncate font-mono">{{ item.link_target }}</span>
        </span>
      </div>
      <span v-if="dirty" class="flex shrink-0 items-center gap-1 text-2xs text-muted-foreground">
        <span class="h-1.5 w-1.5 rounded-full bg-primary" />
        {{ t('library.unsaved') }}
      </span>
      <SegmentedControl
        v-if="!unreadable && !readOnly"
        :model-value="mode"
        :options="modeOptions"
        :stretch="false"
        @update:model-value="setMode"
      />
    </div>

    <Banner v-if="unreadable" tone="destructive" class="m-4">{{ unreadable }}</Banner>

    <template v-else>
      <Banner v-if="item.status === 'puppeteer_link'" tone="warning" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs">
        {{ t('library.puppeteerLinkWarning') }}
      </Banner>
      <Banner v-if="item.warning || item.model_off" tone="warning" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs" data-testid="library-warning">
        <p v-if="item.warning">{{ t('library.itemWarning', { reason: item.warning }) }}</p>
        <p v-if="item.model_off" data-testid="library-model-off">{{ t('library.modelOffHint', { model: item.model }) }}</p>
      </Banner>
      <Banner v-if="linkedInto" tone="warning" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs" data-testid="library-linked-into">
        {{ t('library.memoryLinkedInto', { path: linkedInto }) }}
      </Banner>
      <Banner v-else-if="aliasOf" tone="info" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs" data-testid="library-alias">
        {{ t('library.memoryAlias', { path: aliasOf }) }}
      </Banner>
      <Banner v-else-if="sharedWith" tone="warning" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs" data-testid="library-shared">
        {{ t('library.memoryShared', { path: sharedWith }) }}
      </Banner>
      <Banner v-if="missing" tone="info" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs">
        {{ t('library.memoryMissing') }}
      </Banner>
      <Banner v-if="managedBlocks.length" tone="info" class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs">
        {{ t('memory.managedBlocks', { names: managedBlocks.join(', '), count: managedBlocks.length }, managedBlocks.length) }}
      </Banner>
      <Banner v-if="conflict" tone="warning" live class="shrink-0 rounded-none border-x-0 border-t-0 px-3 text-xs">
        {{ t('library.conflict') }}
        <div class="mt-2 flex flex-wrap items-center gap-1">
          <Button variant="outline" size="xs" @click="openDiff">{{ t('library.viewDiff') }}</Button>
          <Button variant="outline" size="xs" @click="load">{{ t('library.reloadDiscard') }}</Button>
          <Button variant="destructive" size="xs" :disabled="saving" @click="overwrite">{{ t('library.overwrite') }}</Button>
        </div>
      </Banner>

      <div v-if="loading && !file" class="flex flex-1 items-center justify-center text-sm text-muted-foreground">
        {{ t('common.loading') }}
      </div>
      <template v-else-if="file">
        <div v-show="mode === 'edit' && !readOnly" class="flex min-h-0 flex-1 flex-col overflow-hidden">
          <SkillEditor v-model="content" :is-dark="isDark" class="flex-1" />
        </div>
        <div v-if="mode === 'preview' || readOnly" class="min-h-0 flex-1 overflow-auto p-5">
          <div v-mermaid v-copy-code class="markdown-output" v-html="previewHtml" @click="onMarkdownLinkClick" />
        </div>
      </template>
    </template>

    <SyncDiffModal
      v-if="diskSide"
      :open="diffOpen"
      :title="item.name"
      :left="diskSide"
      :right="bufferSide"
      :loading="diffLoading"
      @close="diffOpen = false"
    >
      <template #footer>
        <Button variant="outline" size="sm" @click="reloadFromDiff">{{ t('library.reloadDiscard') }}</Button>
        <Button variant="destructive" size="sm" :disabled="saving" @click="overwriteFromDiff">{{ t('library.overwrite') }}</Button>
      </template>
    </SyncDiffModal>
  </section>
</template>
