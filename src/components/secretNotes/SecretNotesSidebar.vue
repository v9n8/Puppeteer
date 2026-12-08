<script setup lang="ts">
// Left pane of the Notes screen in scope Secret or All — the sibling of
// ItemSidebar, same layout: search + the window's pin / lock, project filter +
// "+ New", then the notes list (notes/NoteListPanel: filters, sort, groups, drag
// to reorder). The footer holds the vault itself: the auto-lock note and Change
// password.
//
// A secret row has no preview (the content is only fetched on Reveal), and a
// secret note is found by its title only: a hint under the search says so.
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  AlertCircle,
  Folder,
  Lock,
  Pin,
  PinOff,
  Plus,
  Search,
  X,
} from 'lucide-vue-next'
import { AppSelect, Banner, Button, Input, Spinner } from '@/components/ui'
import NoteListPanel from '@/components/notes/NoteListPanel.vue'
import type { ListRow } from '@/lib/noteListView'
import type { NotesScope } from '@/lib/noteWork'
import { AUTO_LOCK_CHOICES } from '@/lib/secretVaultTimers'
import { listPaneClass, listPaneHeadClass } from '@/components/listDetail/rowStyles'

defineProps<{
  /** Every note of the scope, unfiltered: the list filters, sorts and groups them. */
  rows: ListRow[]
  scope: Extract<NotesScope, 'all' | 'secret'>
  /** True when the scope holds no note at all (vs. none matching the filters). */
  emptyVault: boolean
  /** `kind:id` of the selected row. */
  selectedKey: string | null
  projectOptions: { value: string; label: string }[]
  /** project id → name, for the chips and group headers. */
  projectNames: Record<string, string>
  pinned: boolean
  /** Notes of an older vault, mergeable with its password. */
  legacyCount: number
  /** Notes whose vault has not reached this device yet. */
  pendingCount: number
  merging: boolean
  autoLockMinutes: number
  /** The always-on-top pin belongs to the window, not to the main window's screen. */
  showPin: boolean
}>()

const search = defineModel<string>('search', { required: true })
const projectFilter = defineModel<string>('project', { required: true })
const mergePassword = defineModel<string>('mergePassword', { required: true })

const emit = defineEmits<{
  select: [row: ListRow]
  add: []
  /** Drag to reorder: every secret note's id in the new order. */
  reorder: [ids: string[]]
  togglePin: []
  lock: []
  merge: []
  changePassword: []
  setAutoLock: [minutes: number]
}>()

const { t } = useI18n()

const autoLockOptions = computed(() =>
  AUTO_LOCK_CHOICES.map((m) => ({ value: String(m), label: t('secretNotes.autoLockChoice', { n: m }, m) })),
)

const panel = ref<InstanceType<typeof NoteListPanel> | null>(null)

defineExpose({
  /** The rows the list holds, in its order. */
  visibleRows: computed<ListRow[]>(() => panel.value?.visibleRows ?? []),
  /** Show a note opened from elsewhere (clears what hides it, expands its group). */
  reveal: (key: string) => panel.value?.reveal(key),
})
</script>

<template>
  <aside class="w-[280px] max-[901px]:w-[256px]" :class="listPaneClass">
    <!-- Search + pin / lock, filter + new -->
    <div class="space-y-2 px-3 py-3" :class="listPaneHeadClass">
      <div class="flex items-center gap-1.5">
        <div class="relative min-w-0 flex-1">
          <Search
            class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted-foreground"
          />
          <Input v-model="search" class="pl-8 pr-7" :placeholder="t('secretNotes.search')" />
          <button
            v-if="search"
            type="button"
            class="absolute right-2 top-1/2 -translate-y-1/2 cursor-pointer text-muted-foreground hover:text-foreground"
            :title="t('item.clearSearch')"
            @click="search = ''"
          >
            <X class="h-3.5 w-3.5" />
          </button>
        </div>
        <Button
          v-if="showPin"
          :variant="pinned ? 'primary' : 'outline'"
          size="icon"
          class="shrink-0"
          :aria-pressed="pinned"
          :title="pinned ? t('item.unpin') : t('item.pin')"
          :aria-label="pinned ? t('item.unpin') : t('item.pin')"
          @click="emit('togglePin')"
        >
          <component :is="pinned ? Pin : PinOff" class="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="outline"
          size="icon"
          class="shrink-0"
          :title="t('secretNotes.lock')"
          :aria-label="t('secretNotes.lock')"
          @click="emit('lock')"
        >
          <Lock class="h-3.5 w-3.5" />
        </Button>
      </div>
      <div class="flex items-center gap-1.5">
        <div class="min-w-0 flex-1">
          <AppSelect v-model="projectFilter" :options="projectOptions" size="sm">
            <template #leading>
              <Folder class="h-3.5 w-3.5 text-muted-foreground" />
            </template>
          </AppSelect>
        </div>
        <Button size="sm" class="shrink-0" @click="emit('add')">
          <Plus class="h-3.5 w-3.5" />
          {{ t('secretNotes.new') }}
        </Button>
      </div>
      <p class="text-2xs text-muted-foreground">{{ t('notesScope.searchHint') }}</p>
    </div>

    <NoteListPanel
      ref="panel"
      v-model:search="search"
      v-model:project="projectFilter"
      :rows="rows"
      :scope="scope"
      :selected-key="selectedKey"
      :project-names="projectNames"
      :empty-store="emptyVault"
      @select="emit('select', $event)"
      @reorder="(_kind, ids) => emit('reorder', ids)"
    >
      <template #before>
        <!-- Notes of another vault (backup import): merge with its password. -->
        <form v-if="legacyCount" class="mb-2" @submit.prevent="emit('merge')">
          <Banner tone="warning" :icon="AlertCircle">
            <p>{{ t('secretNotes.merge.help', { n: legacyCount }) }}</p>
            <div class="mt-1.5 flex items-center gap-1.5">
              <Input
                v-model="mergePassword"
                type="password"
                autocomplete="off"
                size="xs"
                :placeholder="t('secretNotes.merge.password')"
              />
              <Button type="submit" size="xs" class="shrink-0" :disabled="merging || !mergePassword">
                <Spinner v-if="merging" size="xs" />
                {{ t('secretNotes.merge.button') }}
              </Button>
            </div>
          </Banner>
        </form>
        <p v-if="pendingCount" class="mb-2 px-1.5 text-2xs text-muted-foreground">
          {{ t('secretNotes.pending', { n: pendingCount }) }}
        </p>
      </template>
      <template #empty>
        <div class="px-3 py-8 text-center">
          <p class="text-xs text-muted-foreground">{{ t('secretNotes.empty') }}</p>
          <p class="mt-1 text-2xs text-muted-foreground/70">{{ t('secretNotes.emptyHint') }}</p>
        </div>
      </template>
    </NoteListPanel>

    <!-- The vault: auto-lock + change password. -->
    <div class="flex shrink-0 flex-col gap-1.5 border-t border-border px-3 py-2 text-2xs text-muted-foreground">
      <i18n-t keypath="secretNotes.autoLock" tag="div" class="flex flex-wrap items-center gap-x-1.5 gap-y-1">
        <template #choice>
          <AppSelect
            :model-value="String(autoLockMinutes)"
            :options="autoLockOptions"
            size="chip"
            :aria-label="t('secretNotes.autoLockLabel')"
            @update:model-value="emit('setAutoLock', Number($event))"
          />
        </template>
      </i18n-t>
      <button
        type="button"
        class="inline-flex min-h-7 cursor-pointer items-center self-start px-0.5 py-1 leading-[1.4] underline-offset-2 hover:text-foreground hover:underline"
        @click="emit('changePassword')"
      >
        {{ t('secretNotes.password.title') }}
      </button>
    </div>
  </aside>
</template>
