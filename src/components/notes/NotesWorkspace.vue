<script setup lang="ts">
// The Notes screen (`/notes?scope=all|secret&project=&id=`): regular notes
// (scope Regular, components/items/ItemListPane.vue), the vault's secret notes
// (Secret) or both in one list (All) — the last two in
// components/secretNotes/SecretNotesPane.vue, behind the vault gate while the
// vault is locked. Both panes show the same frame (components/notes/NotesBrowser).
// Hosted by the main window (views/NotesView.vue) and by the one Notes window
// (views/SecretNotesWindow.vue), which add Detach / Move back. The header holds the
// scope's note count, "+ New note" (the pane on screen decides where it is written),
// Lock now while the vault is open, the options popover (the reminder lead,
// NotesOptionsPopover) and, in the window, the pin.
//
// The scope switch shows only when both features are on (lib/notesScope): no vault
// means Regular only, the vault without regular notes means Secret only. Switching
// to Regular hides the secret notes without locking the vault; leaving the screen
// locks it (the host). An unsaved edit in the pane being left is asked about first.
// The scope is never stored: the host opens on what its address names.
//
// In the main window the selection bar stays off while the vault is unlocked, for
// the whole life of the screen and whatever the scope (composables/useVaultOpenGuard).
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { type UnlistenFn } from '@tauri-apps/api/event'
import { Lock, Plus, TextSelect } from 'lucide-vue-next'
import { Button, CountPill, PageHeader, SegmentedControl } from '@/components/ui'
import WindowPinButton from '@/components/WindowPinButton.vue'
import NotesOptionsPopover from '@/components/notes/NotesOptionsPopover.vue'
import ItemListPane from '@/components/items/ItemListPane.vue'
import SecretNotesPane from '@/components/secretNotes/SecretNotesPane.vue'
import { setVaultOpenHere } from '@/composables/useVaultOpenGuard'
import { allowedScope, scopeOptions, type NotesFeatures, type NotesSelect } from '@/lib/notesScope'
import type { NotesScope } from '@/lib/noteWork'
import { onVaultChanged, vaultStatus } from '@/lib/secretVault'
import { useFeaturesStore } from '@/stores/features'

const props = defineProps<{
  mode: 'main' | 'window'
  /** The project the screen was opened from: the default filter and "+ New" project. */
  projectId?: string | null
  /** The note to select once loaded (of the opening scope). */
  noteId?: string | null
  /** Window mode: the window is pinned on top. */
  pinned?: boolean
}>()

/** The scope asked for; what shows is that as the features allow it. */
const scope = defineModel<NotesScope>('scope', { required: true })

const emit = defineEmits<{
  togglePin: []
  /** The project filter and, in Regular, the selected note, for the host's address. */
  located: [loc: { projectId: string; id: string | null }]
}>()

const { t } = useI18n()
const features = useFeaturesStore()

const on = computed<NotesFeatures>(() => ({
  notesOn: features.isOn('productivity.notes'),
  vaultOn: features.isOn('productivity.secret_vault'),
}))
const shown = computed(() => allowedScope(scope.value, on.value))
const inVault = (s: NotesScope) => s !== 'regular'
const options = computed(() => scopeOptions(on.value).map((value) => ({ value, label: t(`notesScope.scope.${value}`) })))

const regularPane = ref<InstanceType<typeof ItemListPane> | null>(null)
const vaultPane = ref<InstanceType<typeof SecretNotesPane> | null>(null)

/** What the pane mounting next opens on. */
const nextNoteId = ref<string | null>(props.noteId ?? null)
const contextProject = ref<string | null>(props.projectId ?? null)
/** Regular: the list's project filter and selected note. */
const regularProject = ref(props.projectId ?? '')
const regularId = ref<string | null>(null)
/** All / Secret: the vault pane's project filter (a secret note's id never reaches the host). */
const vaultProject = ref(props.projectId ?? '')
watch([shown, regularProject, regularId, vaultProject], () =>
  emit(
    'located',
    inVault(shown.value) ? { projectId: vaultProject.value, id: null } : { projectId: regularProject.value, id: regularId.value },
  ),
)

/** The vault is open on screen: Lock now shows (main window: the selection bar is off). */
const vaultOpen = computed(() => inVault(shown.value) && !!vaultPane.value?.unlocked)

/** The note count of the scope on screen (null: not loaded, or the vault locked). */
const count = computed(() => (inVault(shown.value) ? vaultPane.value?.total : regularPane.value?.total) ?? null)
/** Secret can only write into an open vault. */
const canCreate = computed(() => shown.value !== 'secret' || vaultOpen.value)

function startCreate() {
  if (inVault(shown.value)) void vaultPane.value?.startCreate()
  else regularPane.value?.startCreate()
}

/** An unsaved edit in the pane on screen is asked about; true = go ahead (a secret draft is dropped). */
async function confirmLeave(): Promise<boolean> {
  if (inVault(shown.value)) return (await vaultPane.value?.confirmLeave()) ?? true
  return (await regularPane.value?.confirmDiscard()) ?? true
}

function hasUnsaved(): boolean {
  return inVault(shown.value) ? !!vaultPane.value?.hasUnsaved() : !!regularPane.value?.hasUnsavedEdit()
}

/**
 * Go where asked: another scope (asking about an unsaved edit the switch drops), a
 * project, a note. False when the user kept the edit.
 */
async function applySelect(loc: NotesSelect): Promise<boolean> {
  const next = allowedScope(loc.scope ?? shown.value, on.value)
  if (inVault(next) !== inVault(shown.value)) {
    // The other pane mounts: it opens on the note and project asked for.
    if (!(await confirmLeave())) return false
    nextNoteId.value = loc.id ?? null
    if (loc.projectId !== undefined) {
      contextProject.value = loc.projectId
      regularProject.value = loc.projectId ?? ''
    }
    scope.value = next
    return true
  }
  // All → Secret keeps the pane but drops the regular note shown in it.
  if (shown.value === 'all' && next === 'secret' && !((await vaultPane.value?.confirmDropRegular()) ?? true)) return false
  scope.value = next
  await nextTick()
  if (inVault(next)) {
    if (loc.projectId !== undefined || loc.id) vaultPane.value?.applySelect({ projectId: loc.projectId, id: loc.id ?? null })
    return true
  }
  regularPane.value?.setScope(loc.projectId)
  if (loc.id) await regularPane.value?.selectFresh(loc.id)
  return true
}

/** Make secret in Regular: show the vault, on the moved note (null: the gate to unlock or create it). */
function onOpenSecret(id: string | null) {
  void applySelect({ scope: 'secret', id })
}

// ── Selection guard (main window) ──────────────────────────────────────────────
// The main window's webview also renders sessions and other pages, so the selection
// bar (Quote, Translate, Copy MD, Note) stays off while the vault is unlocked. Regular
// hides the secret notes but keeps the vault open, and the vault pane unmounts there:
// the screen, not the pane, follows the vault. The Notes window never shows the bar.
let guardLive = true
let statusReads = 0

/** The pane on screen shows the vault unlocked: the guard is on whatever a read says. */
const paneUnlocked = () => !!vaultPane.value?.unlocked

async function readVaultOpen() {
  const read = ++statusReads
  try {
    const open = (await vaultStatus()).unlocked
    // An older read answering late, or the screen gone: not ours to set any more.
    if (guardLive && read === statusReads) setVaultOpenHere(open || paneUnlocked())
  } catch (e) {
    // Unknown: the guard keeps what it last knew, but never stays off over an unlocked pane.
    if (guardLive && read === statusReads && paneUnlocked()) setVaultOpenHere(true)
    console.warn('[notes] vault status read failed', e)
  }
}

if (props.mode === 'main') {
  let offVault: UnlistenFn | null = null
  onMounted(async () => {
    try {
      // Locked or unlocked anywhere (Lock now, auto-lock, another window).
      const off = await onVaultChanged(() => void readVaultOpen())
      if (guardLive) offVault = off
      else off()
    } catch {
      /* running outside the Tauri shell */
    }
    await readVaultOpen()
  })
  // The pane unlocked, locked or mounted: read again at once; unlocked turns the guard on
  // before the read answers.
  watch(
    () => vaultPane.value?.unlocked,
    (unlocked) => {
      if (unlocked) setVaultOpenHere(true)
      void readVaultOpen()
    },
  )
  onBeforeUnmount(() => {
    guardLive = false
    offVault?.()
    setVaultOpenHere(false)
  })
}

defineExpose({
  applySelect,
  confirmLeave,
  hasUnsaved,
  /** Drop revealed secret content (the host leaves). */
  hideContent: () => vaultPane.value?.hideContent(),
})
</script>

<template>
  <div class="flex h-full min-h-0 flex-col bg-background">
    <PageHeader v-if="mode === 'main'" :title="t('item.navNotes')" :count="count" class="@container/notesheader">
      <template #meta>
        <SegmentedControl
          v-if="options.length"
          :model-value="shown"
          :options="options"
          :stretch="false"
          radio
          :aria-label="t('notesScope.scopeLabel')"
          @update:model-value="applySelect({ scope: $event })"
        />
        <!-- The main window also renders sessions and other pages: the bar stays off while the vault is open. -->
        <p v-if="vaultOpen" class="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
          <TextSelect class="h-4 w-4 shrink-0" aria-hidden="true" />
          <span class="truncate">{{ t('secretNotes.toolbarOffNotice') }}</span>
        </p>
      </template>
      <template #actions>
        <Button v-if="vaultOpen" variant="outline" size="sm" :title="t('secretNotes.lockNow')" @click="vaultPane?.lockNow()">
          <Lock class="h-4 w-4" aria-hidden="true" />
          <span class="@max-[50rem]/notesheader:hidden">{{ t('secretNotes.lockNow') }}</span>
        </Button>
        <NotesOptionsPopover mode="main" />
        <Button size="sm" :disabled="!canCreate" @click="startCreate">
          <Plus class="h-4 w-4" aria-hidden="true" />
          {{ t('item.newNote') }}
        </Button>
        <slot name="actions" />
      </template>
    </PageHeader>
    <header v-else class="flex h-10 shrink-0 items-center gap-2 border-b border-border/60 px-3">
      <div class="flex min-w-0 flex-1 items-center gap-2">
        <h1 class="min-w-0 truncate text-sm font-semibold">{{ t('item.navNotes') }}</h1>
        <CountPill v-if="count !== null">{{ count }}</CountPill>
      </div>
      <SegmentedControl
        v-if="options.length"
        :model-value="shown"
        :options="options"
        :stretch="false"
        radio
        :aria-label="t('notesScope.scopeLabel')"
        @update:model-value="applySelect({ scope: $event })"
      />
      <Button
        v-if="vaultOpen"
        variant="ghost"
        size="icon-sm"
        :title="t('secretNotes.lockNow')"
        :aria-label="t('secretNotes.lockNow')"
        @click="vaultPane?.lockNow()"
      >
        <Lock class="h-3.5 w-3.5" />
      </Button>
      <Button size="xs" :disabled="!canCreate" @click="startCreate">
        <Plus class="h-3.5 w-3.5" aria-hidden="true" />
        {{ t('item.newNote') }}
      </Button>
      <NotesOptionsPopover mode="window" />
      <WindowPinButton :pinned="!!pinned" @toggle="emit('togglePin')" />
      <slot name="actions" />
    </header>

    <div class="min-h-0 flex-1">
      <ItemListPane
        v-if="shown === 'regular'"
        ref="regularPane"
        v-model:project="regularProject"
        :initial-id="nextNoteId"
        :context-project-id="contextProject"
        @selected="regularId = $event"
        @open-secret="onOpenSecret"
      />
      <SecretNotesPane
        v-else
        ref="vaultPane"
        :project-id="contextProject"
        :note-id="nextNoteId"
        :include-regular="shown === 'all'"
        @project-filter="vaultProject = $event"
      />
    </div>
  </div>
</template>
