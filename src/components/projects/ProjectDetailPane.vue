<script setup lang="ts">
// Right column of the Projects page: the selected project's header, its tabs
// (the five settings groups, UX-50) and, under each tab, a row of its sections.
// Management only — nothing here opens a session.
import { computed, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Code2, Eye, EyeOff, FolderOpen, SquareTerminal } from 'lucide-vue-next'
import { Banner, Button } from '@/components/ui'
import DetailHeader from '@/components/listDetail/DetailHeader.vue'
import ProjectSessionDefaults from '@/components/ProjectSessionDefaults.vue'
import ResponseStylesSettings from '@/components/settings/ResponseStylesSettings.vue'
import ProjectFlags from '@/components/projects/ProjectFlags.vue'
import ProjectModels from '@/components/projects/ProjectModels.vue'
import ProjectOverview from '@/components/projects/ProjectOverview.vue'
import ProjectConnections from '@/components/projects/ProjectConnections.vue'
import ProjectLibrary from '@/components/projects/ProjectLibrary.vue'
import ProjectServers from '@/components/projects/ProjectServers.vue'
import ProjectWorktreeScripts from '@/components/projects/ProjectWorktreeScripts.vue'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useToast } from '@/composables/useToast'
import { invoke } from '@/lib/tauri'
import { projectIcon, projectTileClass } from '@/lib/projectAppearance'
import { PROJECT_TABS, type ProjectPlace } from '@/lib/projectList'
import { onTablistKeydown } from '@/lib/tablistKeys'
import {
  PROJECT_SECTIONS, projectNav, sectionGroup, tabSection, type ProjectSectionId,
} from '@/lib/projectSections'
import { useProjectsStore, type Project } from '@/stores/projects'
import { useWorkspaceTabsStore } from '@/stores/workspaceTabs'

const props = defineProps<{ project: Project }>()
const place = defineModel<ProjectPlace>('place', { required: true })

defineSlots<{
  /** Before the project tile (e.g. the button that opens the list on a narrow window). */
  leading?: () => unknown
  /** After the header's own buttons (e.g. the quick view's close button, UX-52). */
  actions?: () => unknown
}>()

const { t } = useI18n()
const { toast } = useToast()
const { toastError } = useFeatureErrorToast()
const store = useProjectsStore()
const tabsStore = useWorkspaceTabsStore()

// Opening a project scans it once for sync conflicts; the open ones add a Conflicts
// section to the Library tab. The last answer stays on screen until the scan ends.
watch(() => props.project.id, (id) => {
  store.checkProjectConflicts(id).catch(e => console.warn('sync conflict scan failed', e))
}, { immediate: true })
const totalConflicts = computed(() => store.projectConflicts[props.project.id]?.length ?? 0)
// Resolving the last conflict leaves the section on screen (empty state) until the user moves away.
const showConflicts = computed(() => totalConflicts.value > 0 || place.value.section === 'conflicts')

const sections = computed(() =>
  projectNav(PROJECT_SECTIONS, showConflicts.value).find(g => g.id === place.value.tab)!.sections,
)
const section = computed(() => tabSection(place.value.tab, place.value.section, showConflicts.value))
// Per-instance prefix for the tab / tabpanel ids (aria-controls, aria-labelledby).
const uid = useId()

function openSection(id: ProjectSectionId) {
  place.value = { tab: sectionGroup(id), section: id }
}

// --- Actions ---
async function openWith(action: () => Promise<void>) {
  try {
    await action()
  } catch (e) {
    toastError(e, { summary: t('projects.openFailed') })
  }
}
const openInVscode = () => openWith(() => store.openInVscode(props.project.path))
const openInFolder = () => openWith(() => store.openInFolder(props.project.path))
const openInTerminal = () => openWith(async () => {
  const settings = await invoke<{ terminal_app: string }>('get_settings')
  await store.openInTerminal(props.project.path, settings.terminal_app)
})

async function toggleHidden() {
  const project = props.project
  const hidden = !project.hidden
  try {
    await store.updateAppearance(project, { hidden })
    // Its tab goes too; opening the project again brings the tab back.
    if (hidden) tabsStore.close(project.id)
    toast.success(t(hidden ? 'projects.toastHidden' : 'projects.toastShown', { name: project.name }))
  } catch (e) {
    toastError(e, { summary: t('projects.hideFailed') })
  }
}
</script>

<template>
  <div class="flex min-h-0 min-w-0 flex-1 flex-col">
    <DetailHeader :title="project.name">
      <template #leading>
        <slot name="leading" />
        <span
          class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md border"
          :class="projectTileClass(project.color)"
        >
          <component :is="projectIcon(project.icon)" class="h-3.5 w-3.5" />
        </span>
      </template>
      <template #meta>
        <span class="font-mono" :title="project.path">{{ project.path }}</span>
      </template>
      <template #actions>
        <Button variant="outline" size="icon" :title="t('projects.openInVscode')" :aria-label="t('projects.openInVscode')" @click="openInVscode">
          <Code2 class="h-3.5 w-3.5" />
        </Button>
        <Button variant="outline" size="icon" :title="t('projects.openFolder')" :aria-label="t('projects.openFolder')" @click="openInFolder">
          <FolderOpen class="h-3.5 w-3.5" />
        </Button>
        <Button variant="outline" size="icon" :title="t('projects.openInTerminal')" :aria-label="t('projects.openInTerminal')" @click="openInTerminal">
          <SquareTerminal class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="outline"
          size="icon"
          :title="project.hidden ? t('projects.unhideProject') : t('projects.hideProject')"
          :aria-label="project.hidden ? t('projects.unhideProject') : t('projects.hideProject')"
          @click="toggleHidden"
        >
          <component :is="project.hidden ? Eye : EyeOff" class="h-3.5 w-3.5" />
        </Button>
        <slot name="actions" />
      </template>
    </DetailHeader>

    <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
    <div class="flex shrink-0 gap-0.5 overflow-x-auto border-b border-border bg-card px-4 text-xs" role="tablist" :aria-label="project.name" @keydown="onTablistKeydown">
      <button
        v-for="id in PROJECT_TABS"
        :id="`${uid}-group-${id}`"
        :key="id"
        type="button"
        role="tab"
        :aria-selected="place.tab === id"
        :aria-controls="place.tab === id ? `${uid}-group-panel` : undefined"
        :tabindex="place.tab === id ? 0 : -1"
        class="shrink-0 cursor-pointer whitespace-nowrap border-b-2 px-2.5 py-2 font-medium transition-colors"
        :class="place.tab === id ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground'"
        @click="place = { tab: id, section: null }"
      >
        {{ t(`projectDetail.groups.${id}`) }}
      </button>
    </div>

    <div :id="`${uid}-group-panel`" role="tabpanel" :aria-labelledby="`${uid}-group-${place.tab}`" class="min-h-0 flex-1 overflow-y-auto px-5 pb-6">
      <!-- Sections of the tab -->
      <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
      <div class="flex flex-wrap gap-x-0.5 border-b border-border" role="tablist" :aria-label="t(`projectDetail.groups.${place.tab}`)" @keydown="onTablistKeydown">
        <button
          v-for="s in sections"
          :id="`${uid}-section-${s.id}`"
          :key="s.id"
          type="button"
          role="tab"
          class="-mb-px flex h-9 cursor-pointer items-center gap-1.5 whitespace-nowrap border-b-2 px-2.5 text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
          :class="[
            section === s.id ? 'border-primary font-medium text-foreground' : 'border-transparent hover:text-foreground',
            section !== s.id && (s.id === 'conflicts' ? 'text-warning' : 'text-muted-foreground'),
          ]"
          :aria-selected="section === s.id"
          :aria-controls="section === s.id ? `${uid}-section-panel` : undefined"
          :tabindex="section === s.id ? 0 : -1"
          @click="place = { tab: place.tab, section: s.id }"
        >
          <component :is="s.icon" class="h-3.5 w-3.5 shrink-0" />
          {{ t('projectDetail.sections.' + s.id) }}
          <span v-if="s.id === 'conflicts'" class="text-2xs tabular-nums text-warning">{{ totalConflicts }}</span>
        </button>
      </div>

      <Banner v-if="totalConflicts > 0 && section !== 'conflicts'" tone="warning" class="mt-3 max-w-lg">
        <p class="text-xs font-medium text-warning">{{ t('projectDetail.conflictBannerTitle') }}</p>
        <p class="mt-0.5 text-muted-foreground">
          {{ t('projectDetail.conflictBannerBody', { count: totalConflicts }) }}
        </p>
        <template #actions>
          <button
            type="button"
            class="min-h-7 cursor-pointer text-xs font-medium text-warning hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            @click="openSection('conflicts')"
          >
            {{ t('projectDetail.viewConflicts') }}
          </button>
        </template>
      </Banner>

      <div :id="`${uid}-section-panel`" role="tabpanel" :aria-labelledby="`${uid}-section-${section}`">
        <ProjectOverview v-if="section === 'overview'" :project="project" @open="openSection" />
        <div v-else class="pt-4">
          <!-- Session defaults (UX-19): engine, models, mode, effort, style, Claude account -->
          <ProjectSessionDefaults v-if="section === 'session'" :project="project" />
          <!-- This project's own response styles -->
          <div v-else-if="section === 'styles'" class="max-w-lg">
            <ResponseStylesSettings :project-id="project.id" />
          </div>
          <ProjectFlags v-else-if="section === 'flags'" :project="project" />
          <ProjectModels v-else-if="section === 'model'" :project="project" @open="openSection" />
          <ProjectConnections v-else-if="place.tab === 'connections'" :project="project" :section="section as 'accounts'" :account-type="place.type ?? null" />
          <ProjectLibrary v-else-if="place.tab === 'library'" :project="project" :section="section as 'files'" />
          <ProjectWorktreeScripts v-else-if="section === 'worktree'" :project="project" />
          <ProjectServers v-else-if="place.tab === 'servers'" :project="project" :section="section as 'deploy'" />
        </div>
      </div>
    </div>
  </div>
</template>
