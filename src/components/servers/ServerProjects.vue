<script setup lang="ts">
// Projects tab of a server's detail (V3-52): the live Projects that switched this
// server on, read fresh whenever the server changes, plus attach / detach from this
// side. Roles stay in the DB but are not shown: a Project either uses the server or not.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { ArrowUpRight, Plus } from 'lucide-vue-next'
import { Banner, Button, Input } from '@/components/ui'
import DetailSection from '@/components/listDetail/DetailSection.vue'
import { useToast } from '@/composables/useToast'
import { useUndoToast } from '@/composables/useUndoToast'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { projectIcon, projectTileClass } from '@/lib/projectAppearance'
import { projectPageQuery } from '@/lib/projectSections'
import { backendErrorText } from '@/lib/backendError'
import { parentLock } from '@/lib/configLock'
import { escUnlessIme } from '@/lib/imeKey'
import { attachableProjects } from '@/lib/serverProjects'
import { useServersStore, type ServerProject } from '@/stores/servers'
import { useProjectsStore, type Project } from '@/stores/projects'
import { useFeaturesStore } from '@/stores/features'

const props = defineProps<{ serverId: string }>()

const { t } = useI18n()
const router = useRouter()
const store = useServersStore()
const projectsStore = useProjectsStore()
const features = useFeaturesStore()
const { toast } = useToast()
const { undoable } = useUndoToast()
const { toastError } = useFeatureErrorToast()

const projects = ref<ServerProject[]>([])
const error = ref<string | null>(null)
const loading = ref(true)
/** Id of the Project being attached or detached; one write at a time. */
const busy = ref<string | null>(null)

// The backend refuses to attach while the VPS module is off (detach stays allowed).
// `isOn` is false until the feature tree loads, so the button waits for it too.
const attachLocked = computed(() => parentLock(features.isOn('infra_access.vps')) !== null)

const pickerOpen = ref(false)
const query = ref('')
const pickerEl = ref<HTMLElement | null>(null)
// Holds the attach button: a disabled Button with a title renders inside a wrapper span.
const attachWrap = ref<HTMLElement | null>(null)
const unattached = computed(() => attachableProjects(projectsStore.projects, projects.value, ''))
const offered = computed(() => attachableProjects(projectsStore.projects, projects.value, query.value))

async function load(id: string) {
  loading.value = true
  error.value = null
  try {
    const list = await store.listProjectsOf(id)
    if (id === props.serverId) projects.value = list
  } catch (e) {
    if (id !== props.serverId) return
    projects.value = []
    error.value = backendErrorText(e, t)
  } finally {
    if (id === props.serverId) loading.value = false
  }
}

/** Reload only while the user is still on `id` (`load` for a server left behind would keep the spinner on). */
async function reloadIfCurrent(id: string) {
  if (id === props.serverId) await load(id)
}

// A picker opened for the server the user left must never attach to the new one.
watch(() => props.serverId, (id) => {
  closePicker(false)
  busy.value = null
  void load(id)
}, { immediate: true })

watch(attachLocked, (locked) => {
  if (locked) closePicker(false)
})

function open(projectId: string) {
  router.push({ path: '/projects', query: projectPageQuery(projectId, 'deploy') })
    .catch((e) => console.error('[serverProjects] cannot open the Project', e))
}

function openPicker() {
  if (attachLocked.value) return
  pickerOpen.value = true
  query.value = ''
  // Fresh list, so a Project created meanwhile shows; a failure lands in projectsStore.error.
  void projectsStore.fetchProjects()
  void nextTick(() => pickerEl.value?.querySelector('input')?.focus())
}

const listEl = ref<HTMLElement | null>(null)

/** After a detach removed the focused row: the Detach button now at `index`, else Attach. */
function focusAfterDetach(index: number) {
  void nextTick(() => {
    const next = listEl.value?.querySelectorAll<HTMLButtonElement>('button[data-detach]')[index]
    ;(next ?? attachWrap.value?.querySelector('button'))?.focus()
  })
}

function closePicker(refocus: boolean) {
  pickerOpen.value = false
  query.value = ''
  if (refocus) void nextTick(() => attachWrap.value?.querySelector('button')?.focus())
}

async function attach(project: Project) {
  if (busy.value || attachLocked.value) return
  const serverId = props.serverId
  busy.value = project.id
  try {
    await store.mapToProject(project.id, serverId, '')
    // Clear first: focus() on the still-disabled Attach button would drop focus to the page.
    busy.value = null
    closePicker(true)
    await reloadIfCurrent(serverId)
    toast.success(t('servers.projects.attached', { project: project.name }))
  } catch (e) {
    toastError(e, { summary: t('servers.projects.attachFailed', { project: project.name }) })
  } finally {
    if (serverId === props.serverId) busy.value = null
  }
}

// Removes every role the server has in the Project, as the Project's own Servers tab does.
async function detach(row: ServerProject) {
  if (busy.value) return
  const serverId = props.serverId
  const roles = [...row.roles]
  const name = row.name
  const index = projects.value.findIndex((p) => p.id === row.id)
  let detached = false
  busy.value = row.id
  try {
    for (const role of roles) await store.unmap(row.id, serverId, role)
    detached = true
    await reloadIfCurrent(serverId)
    const message = t('servers.projects.detached', { project: name })
    // Undo maps again, which the backend refuses while the module is off: no dead button then.
    if (attachLocked.value) {
      toast.success(message)
      return
    }
    undoable(message, async () => {
      try {
        // The same roles come back, not just the default one.
        for (const role of roles) await store.mapToProject(row.id, serverId, role)
      } finally {
        // A half-done Undo still shows the true list; the error reaches the Undo toast.
        await reloadIfCurrent(serverId)
      }
    })
  } catch (e) {
    toastError(e, { summary: t('servers.projects.detachFailed', { project: name }) })
    // Some roles may be gone already: show what is really left.
    await reloadIfCurrent(serverId)
  } finally {
    if (serverId === props.serverId) {
      busy.value = null
      // The focused row is gone; buttons are enabled again only now that busy is clear.
      if (detached) focusAfterDetach(index)
    }
  }
}
</script>

<template>
  <DetailSection :title="t('servers.projects.title')" :hint="t('servers.projects.hint')">
    <template #actions>
      <span ref="attachWrap" class="inline-flex">
        <Button
          variant="ghost"
          size="xs"
          :disabled="attachLocked || busy !== null"
          :title="attachLocked ? t('projectDetail.lockedFeature') : undefined"
          :aria-expanded="pickerOpen"
          @click="pickerOpen ? closePicker(true) : openPicker()"
        >
          <Plus class="h-3 w-3" />
          {{ t('servers.projects.attach') }}
        </Button>
      </span>
    </template>

    <!-- A disabled button shows no tooltip on every platform, so the reason is visible text. -->
    <p v-if="features.loaded && attachLocked" class="text-2xs text-muted-foreground">
      {{ t('projectDetail.lockedFeature') }}
    </p>

    <div
      v-if="pickerOpen"
      ref="pickerEl"
      class="space-y-2 rounded-md border border-border p-2"
    >
      <Input
        v-model="query"
        :placeholder="t('servers.projects.searchPlaceholder')"
        :aria-label="t('servers.projects.searchPlaceholder')"
        @keydown.esc.stop="escUnlessIme($event, () => closePicker(true))"
      />
      <Banner v-if="projectsStore.error" tone="destructive">
        {{ t('servers.projects.projectsLoadFailed', { error: projectsStore.error }) }}
      </Banner>
      <p v-if="!projectsStore.loading && !projectsStore.error && unattached.length === 0" class="text-2xs text-muted-foreground">
        {{ t('servers.projects.noneToAttach') }}
      </p>
      <p v-else-if="offered.length === 0 && query.trim()" class="text-2xs text-muted-foreground">
        {{ t('servers.projects.noMatch', { query: query.trim() }) }}
      </p>
      <ul v-if="offered.length" class="max-h-56 space-y-0.5 overflow-y-auto">
        <li v-for="project in offered" :key="project.id">
          <button
            type="button"
            class="flex w-full min-w-0 items-center gap-2.5 rounded-md px-2 py-1 text-left hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
            :disabled="busy !== null"
            @click="attach(project)"
            @keydown.esc.stop="closePicker(true)"
          >
            <span
              class="flex h-6 w-6 shrink-0 items-center justify-center rounded-md border"
              :class="projectTileClass(project.color)"
            >
              <component :is="projectIcon(project.icon)" class="h-3 w-3" />
            </span>
            <span class="min-w-0 flex-1">
              <span class="block truncate text-sm" :title="project.name">{{ project.name }}</span>
              <span class="block truncate font-mono text-2xs text-muted-foreground" :title="project.path">
                {{ project.path }}
              </span>
            </span>
          </button>
        </li>
      </ul>
      <div class="flex justify-end">
        <Button variant="ghost" size="xs" @click="closePicker(true)" @keydown.esc.stop="closePicker(true)">
          {{ t('common.cancel') }}
        </Button>
      </div>
    </div>

    <Banner v-if="error" tone="destructive">{{ t('servers.projects.loadFailed', { error }) }}</Banner>
    <p v-else-if="!loading && projects.length === 0" class="text-2xs text-muted-foreground">
      {{ t('servers.projects.none') }}
    </p>
    <ul v-else ref="listEl" class="space-y-1.5">
      <li
        v-for="project in projects"
        :key="project.id"
        class="flex min-w-0 items-center gap-2.5 rounded-md border border-border/60 px-2.5 py-1.5"
      >
        <span
          class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border"
          :class="projectTileClass(project.color)"
        >
          <component :is="projectIcon(project.icon)" class="h-3.5 w-3.5" />
        </span>
        <span class="min-w-0 flex-1">
          <span class="block truncate text-sm font-medium" :title="project.name">{{ project.name }}</span>
          <span class="block truncate font-mono text-2xs text-muted-foreground" :title="project.path">
            {{ project.path }}
          </span>
        </span>
        <Button variant="ghost" size="xs" class="shrink-0" @click="open(project.id)">
          {{ t('servers.projects.open') }}
          <ArrowUpRight class="h-3 w-3" />
        </Button>
        <Button
          variant="ghost"
          size="xs"
          class="shrink-0"
          :disabled="busy !== null"
          :title="t('servers.projects.detachTitle', { project: project.name })"
          :aria-label="t('servers.projects.detachTitle', { project: project.name })"
          data-detach
          @click="detach(project)"
        >
          {{ t('servers.projects.detach') }}
        </Button>
      </li>
    </ul>
  </DetailSection>
</template>
