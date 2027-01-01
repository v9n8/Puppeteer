<script setup lang="ts">
// Notes as a screen of the main window (`/notes[?scope=all|secret][&project=][&id=]`),
// or of its own window: the saved choice (lib/windowPlacement) decides,
// DetachButton / MergeBackButton move it. The body is
// components/notes/NotesWorkspace.vue, the same the window shows. The address
// follows the scope, the project filter and, in Regular, the selected note, so a
// reload or Open in new window carries them along (never a secret note's id).
//
// The main window also renders sessions and other pages, so leaving the screen
// locks the vault (an unsaved edit is asked about first).
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import DetachButton from '@/components/app/DetachButton.vue'
import NotesWorkspace from '@/components/notes/NotesWorkspace.vue'
import { notesTarget, openNotesWindow } from '@/lib/secretNotesWindow'
import { notesAddress, parseNotesQuery, type NotesFeatures } from '@/lib/notesScope'
import { NOTES_PATH, notesPath } from '@/lib/screenRoutes'
import { vaultLock } from '@/lib/secretVault'
import type { NotesScope } from '@/lib/noteWork'
import { useFeaturesStore } from '@/stores/features'
import { logIgnored, logNavError } from '@/lib/globalErrors'

const route = useRoute()
const router = useRouter()
const features = useFeaturesStore()

const on = (): NotesFeatures => ({
  notesOn: features.isOn('productivity.notes'),
  vaultOn: features.isOn('productivity.secret_vault'),
})

const initial = parseNotesQuery(route.query, on())
const workspace = ref<InstanceType<typeof NotesWorkspace> | null>(null)
const scope = ref<NotesScope>(initial.scope)
/** The project filter and, in Regular, the selected note. */
const located = ref({ projectId: initial.projectId ?? '', id: initial.id })

/** The address this screen wrote last: its own replace is not a request to re-point. */
let written = ''

// Asked again (sidebar, ⌘K, a linked note, a reminder) while the screen is open: re-point it.
// Then settle the address: a re-point that keeps the scope and the filter changes
// nothing syncUrl watches, and a secret note's id must not stay in the address.
watch(
  () => route.fullPath,
  async (path) => {
    if (route.path !== NOTES_PATH || path === written) return
    const loc = parseNotesQuery(route.query, on())
    await workspace.value?.applySelect({ scope: loc.scope, projectId: loc.projectId ?? undefined, id: loc.id })
    await nextTick()
    syncUrl()
  },
)

function syncUrl() {
  if (route.path !== NOTES_PATH) return
  const target = notesPath(notesAddress(scope.value, located.value))
  if (target === route.fullPath) return
  written = target
  router.replace(target).catch((err) => logNavError('notes.syncQuery', err))
}
watch([scope, located], syncUrl)
onMounted(syncUrl)

const detachTarget = computed(() => ({
  ...notesTarget,
  openWindow: () => openNotesWindow(notesAddress(scope.value, located.value)),
}))

// Open in new window asks once, then leaves the screen: the guard must not ask again.
let askedForDetach = false
async function confirmDetach(): Promise<boolean> {
  const ok = (await workspace.value?.confirmLeave()) ?? true
  if (ok) {
    askedForDetach = true
    setTimeout(() => (askedForDetach = false), 2000)
  }
  return ok
}

// Leaving hides what is on screen and locks the vault; unsaved edits are asked about first.
onBeforeRouteLeave(async () => {
  if (!askedForDetach && !((await workspace.value?.confirmLeave()) ?? true)) return false
  workspace.value?.hideContent()
  if (features.isOn('productivity.secret_vault')) await vaultLock().catch((err) => logIgnored('notes.vaultLock', err))
  return true
})
</script>

<template>
  <NotesWorkspace
    ref="workspace"
    v-model:scope="scope"
    mode="main"
    :project-id="initial.projectId"
    :note-id="initial.id"
    @located="located = $event"
  >
    <template #actions>
      <DetachButton :target="detachTarget" :confirm-leave="confirmDetach" />
    </template>
  </NotesWorkspace>
</template>
