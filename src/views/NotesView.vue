<script setup lang="ts">
// Notes as a screen of the main window (`/notes[?scope=all|secret][&project=][&id=]`),
// or of its own window: the saved choice (lib/windowPlacement) decides,
// DetachButton / MergeBackButton move it. The body is
// components/notes/NotesWorkspace.vue, the same the window shows. The address
// follows the scope and, in Regular, the project filter and the selected note, so
// a reload or Open in new window carries them along.
//
// The main window also renders sessions and other pages, so leaving the screen
// locks the vault (an unsaved edit is asked about first).
import { computed, onMounted, ref, watch } from 'vue'
import { onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import DetachButton from '@/components/app/DetachButton.vue'
import NotesWorkspace from '@/components/notes/NotesWorkspace.vue'
import { notesTarget, openNotesWindow } from '@/lib/secretNotesWindow'
import { parseNotesQuery, type NotesFeatures } from '@/lib/notesScope'
import { NOTES_PATH, notesPath } from '@/lib/screenRoutes'
import { vaultLock } from '@/lib/secretVault'
import type { NotesScope } from '@/lib/noteWork'
import { useFeaturesStore } from '@/stores/features'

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
/** Regular: the project filter and the selected note. */
const located = ref({ projectId: initial.projectId ?? '', id: initial.id })

/** The address this screen wrote last: its own replace is not a request to re-point. */
let written = ''

// Asked again (sidebar, ⌘K, a linked note, a reminder) while the screen is open: re-point it.
watch(
  () => route.fullPath,
  (path) => {
    if (route.path !== NOTES_PATH || path === written) return
    const loc = parseNotesQuery(route.query, on())
    void workspace.value?.applySelect({ scope: loc.scope, projectId: loc.projectId ?? undefined, id: loc.id })
  },
)

function syncUrl() {
  if (route.path !== NOTES_PATH) return
  const regular = scope.value === 'regular'
  const target = notesPath({
    scope: scope.value,
    projectId: regular ? located.value.projectId : null,
    id: regular ? located.value.id : null,
  })
  if (target === route.fullPath) return
  written = target
  router.replace(target).catch(() => {})
}
watch([scope, located], syncUrl)
onMounted(syncUrl)

const detachTarget = computed(() => ({
  ...notesTarget,
  openWindow: () =>
    openNotesWindow(
      scope.value === 'regular'
        ? { projectId: located.value.projectId, id: located.value.id }
        : { scope: scope.value },
    ),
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
  if (features.isOn('productivity.secret_vault')) await vaultLock().catch(() => {})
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
