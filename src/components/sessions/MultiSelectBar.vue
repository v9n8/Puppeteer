<script setup lang="ts">
// The bar under the History title while rows are picked (CA-25): how many, then
// Archive (Unarchive in the Archived view), Flag ▾, Mark as read / unread, Trash
// and Clear. Each action runs the single-session command on every picked row;
// running sessions are left
// out of Archive and Trash, protected ones out of Trash, and one toast tells.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { Archive, ArchiveRestore, Flag, Mail, MailOpen, Trash2, X } from 'lucide-vue-next'
import { Button, DropdownItem, DropdownMenu, DropdownSeparator } from '@/components/ui'
import { useSessionFlagsStore } from '@/stores/sessionFlags'
import { useUnreadRunsStore } from '@/stores/unreadRuns'
import { flagLabel, flagMenuGroups } from '@/lib/sessionFlags'
import { swatchClass } from '@/lib/projectAppearance'
import { useRunSession } from './useRunSession'

const { t } = useI18n()
const {
  projectId, archiveView, selectedCount, selectedRuns, bulkBusy, clearSelection, bulkArchive, bulkFlag, bulkUnread, bulkTrash,
} = useRunSession()
const flagsStore = useSessionFlagsStore()
const unreadRuns = useUnreadRunsStore()
// One button (UX-107): "Mark as read" while a picked row is unread, else "Mark as unread".
const anyUnread = computed(() => selectedRuns.value.some((r) => unreadRuns.isUnread(r.id)))

const inArchive = computed(() => archiveView.value === 'archived')
const groups = computed(() => flagMenuGroups(flagsStore.flagsOf(projectId.value)))
</script>

<template>
  <div
    class="flex items-center gap-1 border-t border-border bg-primary/5 px-2 py-1"
    role="toolbar"
    :aria-label="t('run.bulk.toolbar')"
  >
    <span class="min-w-0 flex-1 truncate text-2xs font-medium text-foreground">
      {{ t('run.bulk.selected', { n: selectedCount }) }}
    </span>
    <Button
      variant="ghost"
      size="icon-xs"
      :disabled="bulkBusy"
      :title="inArchive ? t('run.archive.unarchiveAction') : t('run.archive.action')"
      :aria-label="inArchive ? t('run.archive.unarchiveAction') : t('run.archive.action')"
      @click="bulkArchive(!inArchive)"
    >
      <component :is="inArchive ? ArchiveRestore : Archive" class="h-3.5 w-3.5" />
    </Button>
    <DropdownMenu align="right">
      <template #trigger>
        <Button
          variant="ghost"
          size="icon-xs"
          :disabled="bulkBusy"
          :title="t('sessionFlags.menu.set')"
          :aria-label="t('sessionFlags.menu.set')"
        >
          <Flag class="h-3.5 w-3.5" />
        </Button>
      </template>
      <div class="min-w-[12rem]" role="group">
        <DropdownItem @click="bulkFlag(null)">
          <span class="min-w-0 flex-1 truncate">{{ t('sessionFlags.menu.none') }}</span>
        </DropdownItem>
        <template v-for="(group, i) in [groups.shared, groups.project]" :key="i">
          <template v-if="group.length">
            <DropdownSeparator />
            <DropdownItem v-for="flag in group" :key="flag.id" @click="bulkFlag(flag.id)">
              <span class="h-2 w-2 shrink-0 rounded-full" :class="swatchClass(flag.color)" aria-hidden="true" />
              <span class="min-w-0 flex-1 truncate">{{ flagLabel(flag) }}</span>
            </DropdownItem>
          </template>
        </template>
      </div>
    </DropdownMenu>
    <Button
      variant="ghost"
      size="icon-xs"
      :disabled="bulkBusy"
      :title="anyUnread ? t('run.unread.markRead') : t('run.unread.markUnread')"
      :aria-label="anyUnread ? t('run.unread.markRead') : t('run.unread.markUnread')"
      @click="bulkUnread(!anyUnread)"
    >
      <component :is="anyUnread ? MailOpen : Mail" class="h-3.5 w-3.5" />
    </Button>
    <Button
      variant="ghost"
      size="icon-xs"
      class="hover:text-destructive"
      :disabled="bulkBusy"
      :title="t('run.bulk.trash')"
      :aria-label="t('run.bulk.trash')"
      @click="bulkTrash"
    >
      <Trash2 class="h-3.5 w-3.5" />
    </Button>
    <Button
      variant="ghost"
      size="icon-xs"
      :title="t('run.bulk.clear')"
      :aria-label="t('run.bulk.clear')"
      @click="clearSelection"
    >
      <X class="h-3.5 w-3.5" />
    </Button>
  </div>
</template>
