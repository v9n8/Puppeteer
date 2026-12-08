<script setup lang="ts">
// THE Notes window (opened via lib/secretNotesWindow,
// `?secretNotesWindow=1[&scope=all|secret][&projectId=][&id=]`): the shell around
// the Notes screen (components/notes/NotesWorkspace.vue — regular notes, the
// secret notes vault, or both), the same body the main window's `/notes` screen
// shows (views/NotesView.vue). The shell owns what only a window has: the OS title,
// the pin, a re-point from the app, "Move back to main window", and the confirm
// before closing with an unsaved edit.
//
// It keeps the Secret notes window's label (`secret-notes`): the vault commands
// accept it, and the selection bar and snapshots never touch it, whatever the scope.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { ConfirmModal, ToastHost } from '@/components/ui'
import MergeBackButton from '@/components/app/MergeBackButton.vue'
import NotesWorkspace from '@/components/notes/NotesWorkspace.vue'
import { useFloatingWindow } from '@/composables/useFloatingWindow'
import { refreshTray } from '@/lib/tray'
import { SECRET_NOTES_WINDOW_SELECT } from '@/lib/secretNotesWindow'
import { parseNotesQuery, type NotesSelect } from '@/lib/notesScope'
import { notesPath } from '@/lib/screenRoutes'
import type { NotesScope } from '@/lib/noteWork'
import { useFeaturesStore } from '@/stores/features'

const { t } = useI18n()
const { pinned, togglePin } = useFloatingWindow()
const features = useFeaturesStore()

const params = new URLSearchParams(window.location.search)
// The host renders this window only once the features are loaded (AppPopoutHost).
const initial = parseNotesQuery(
  { scope: params.get('scope'), project: params.get('projectId'), id: params.get('id') },
  { notesOn: features.isOn('productivity.notes'), vaultOn: features.isOn('productivity.secret_vault') },
)
const workspace = ref<InstanceType<typeof NotesWorkspace> | null>(null)
const scope = ref<NotesScope>(initial.scope)
/** Regular: the project filter and the selected note. */
const located = ref({ projectId: initial.projectId ?? '', id: initial.id })

/** Where "Move back to main window" lands: the scope, and in Regular the note being read. */
const mergePath = computed(() => {
  const regular = scope.value === 'regular'
  return notesPath({
    scope: scope.value,
    projectId: regular ? located.value.projectId : null,
    id: regular ? located.value.id : null,
  })
})

// The OS title doubles as this window's row in the menu-bar switcher (lib/tray.ts).
// It never names a note: the window may show the vault.
const windowTitle = computed(() => t('item.navNotes'))
watch(
  windowTitle,
  async (value) => {
    document.title = value
    try {
      await getCurrentWindow().setTitle(value)
    } catch {
      /* outside the Tauri shell */
    }
    void refreshTray()
  },
  { immediate: true },
)

const unlisten: UnlistenFn[] = []
/** The close was confirmed: let the next close request through. */
let closing = false

/** This window closes on the move, so an unsaved edit is asked about first. */
async function confirmMerge(): Promise<boolean> {
  return (await workspace.value?.confirmLeave()) ?? true
}

onMounted(async () => {
  try {
    unlisten.push(
      // Reopened from the app: re-point the scope, the project and / or select a note.
      await listen<NotesSelect>(SECRET_NOTES_WINDOW_SELECT, (e) => {
        if (e.payload) void workspace.value?.applySelect(e.payload)
      }),
      // Closing with an unsaved edit asks first.
      await getCurrentWindow().onCloseRequested(async (e) => {
        if (closing || !workspace.value?.hasUnsaved()) return
        e.preventDefault()
        if (!(await workspace.value.confirmLeave())) return
        closing = true
        await getCurrentWindow().destroy()
      }),
    )
  } catch {
    /* running outside the Tauri shell */
  }
})

onBeforeUnmount(() => unlisten.forEach((off) => off()))
</script>

<template>
  <div class="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
    <NotesWorkspace
      ref="workspace"
      v-model:scope="scope"
      mode="window"
      class="min-h-0 flex-1"
      :project-id="initial.projectId"
      :note-id="initial.id"
      :pinned="pinned"
      @located="located = $event"
      @toggle-pin="togglePin"
    >
      <template #actions>
        <MergeBackButton screen="notes" :path="mergePath" :confirm-leave="confirmMerge" />
      </template>
    </NotesWorkspace>
    <!-- The pop-out doesn't mount the main app's dialog/toast hosts. -->
    <ConfirmModal />
    <ToastHost />
  </div>
</template>
