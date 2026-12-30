<script setup lang="ts">
// The side chat panel's header (SE-08): a strip of tabs, one side chat each,
// with "+" (a new one), its own window (SE-41: out, or back to the main window)
// and X (hide the panel); under it the active tab's title (click to rename, SE-60)
// and a ⋯ menu of its actions (a tab with no side chat yet: just X). A middle click
// on a tab closes it as that menu would (SE-61). State lives in useSideChat.
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  ArrowLeftToLine, Hourglass, MoreHorizontal, Pencil, Plus, SquareArrowDownLeft, SquareArrowOutUpRight, SquarePlus, Trash2, X,
} from 'lucide-vue-next'
import { Button, DropdownItem, DropdownMenu, DropdownSeparator, Spinner } from '@/components/ui'
import { useConfirm } from '@/composables/useConfirm'
import { attachFileLabels } from '@/i18n/attachFileLabels'
import { SIDE_CHAT_TAB_PANEL_ID, sideChatTabId, sideChatTabNeighbour, sideChatTabTitle, sideChatTrashStep, type SideChatTab } from '@/lib/sideChat'
import { clip } from '@/lib/windowNames'
import SideChatTitle from './SideChatTitle.vue'
import { useSideChat } from './useSideChat'

const { t } = useI18n()
const { confirm } = useConfirm()
const {
  state, tabs, tab, side, canAddTab, canAddToSession, tabTurn, addTab, selectTab, hide, trash, keep, addToSession,
  inWindow, canMove, detach, dock,
} = useSideChat()
// The move waits for a tab being opened or sent (its fork or message would land in the other window).
const moveTitle = computed(() =>
  !canMove.value ? t('run.sideChat.openWindowWait') : inWindow ? t('run.dockToMain') : t('run.sideChat.openWindow'),
)

const tabEls = new Map<string, HTMLElement>()

function setTabEl(key: string, el: unknown) {
  if (el instanceof HTMLElement) tabEls.set(key, el)
  else tabEls.delete(key)
}

const fileLabels = computed(attachFileLabels)

function titleOf(at: SideChatTab): string {
  return sideChatTabTitle(at, fileLabels.value) ?? t('run.sideChat.untitled')
}

// The hover title also says when a tab only waits on background tasks (SE-55).
function tabTitle(at: SideChatTab): string {
  return tabTurn(at) === 'waiting' ? `${titleOf(at)} — ${t('run.waitingBackground')}` : titleOf(at)
}

// A tab whose fork failed, is still made or waits has no side chat: it closes without asking.
const trashStep = computed(() => (tab.value ? sideChatTrashStep(tab.value) : null))

// The menu hands focus back to its trigger as it closes; the field takes it after that (start focuses on nextTick).
const titleEl = ref<InstanceType<typeof SideChatTitle> | null>(null)
function onRename() {
  titleEl.value?.start()
}

// The ⋯ menu and X close the active tab; a middle click closes the tab under the
// pointer, maybe not the one shown, so the dialog names it (SE-61).
async function onTrash(at: SideChatTab) {
  const ok = sideChatTrashStep(at) === 'drop' || await confirm({
    title: t('run.sideChat.trashTitle', { name: clip(titleOf(at)) }),
    message: t('run.sideChat.trashMessage'),
    confirmLabel: t('run.sideChat.trashConfirm'),
  })
  if (ok) await trash(at.key)
}

// Keyboard: one tab in the Tab order (the focused one, else the active one); ← → move
// the focus between tabs, Enter or Space selects (as in the session tab bar).
const focusedKey = ref<string | null>(null)
const tabStop = computed(() =>
  focusedKey.value && tabs.value.some((at) => at.key === focusedKey.value) ? focusedKey.value : state.value?.activeKey ?? null,
)

function onKeydown(e: KeyboardEvent, key: string) {
  if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return
  e.preventDefault()
  const next = sideChatTabNeighbour(tabs.value, key, e.key === 'ArrowRight' ? 1 : -1)
  if (!next) return
  focusedKey.value = next
  nextTick(() => tabEls.get(next)?.focus())
}

// Many tabs scroll sideways: the selected one stays in view.
// A selection (click, Enter, a new tab) puts the Tab stop back on the active tab.
watch(() => state.value?.activeKey, (key) => {
  focusedKey.value = null
  nextTick(() => {
    if (key) tabEls.get(key)?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  })
}, { immediate: true })
</script>

<template>
  <div class="flex h-9 shrink-0 items-center gap-1 border-b border-border px-2">
    <div role="tablist" :aria-label="t('run.sideChat.tabs')" class="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto">
      <button
        v-for="at in tabs"
        :key="at.key"
        :id="sideChatTabId(at.key)"
        :ref="(el) => setTabEl(at.key, el)"
        type="button"
        role="tab"
        :aria-selected="at.key === state?.activeKey"
        :aria-controls="at.key === state?.activeKey ? SIDE_CHAT_TAB_PANEL_ID : undefined"
        :tabindex="at.key === tabStop ? 0 : -1"
        :title="tabTitle(at)"
        class="flex max-w-[9rem] shrink-0 cursor-pointer items-center gap-1 whitespace-nowrap rounded px-2 py-1 text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="at.key === state?.activeKey ? 'bg-primary/15 font-semibold text-primary' : 'text-muted-foreground hover:bg-muted hover:text-foreground'"
        @click="selectTab(at.key)"
        @mousedown.middle.prevent
        @auxclick.middle="onTrash(at)"
        @keydown="onKeydown($event, at.key)"
      >
        <Spinner v-if="at.phase === 'opening'" size="xs" class="shrink-0" :aria-label="t('run.sideChat.opening')" />
        <Spinner v-else-if="tabTurn(at) === 'turn'" size="xs" class="shrink-0" :aria-label="t('run.sideChat.running')" />
        <Hourglass v-else-if="tabTurn(at) === 'waiting'" class="h-3 w-3 shrink-0" role="img" :aria-label="t('run.waitingBackground')" />
        <Hourglass v-else-if="at.phase === 'wait' || at.held !== null" class="h-3 w-3 shrink-0" />
        <span class="truncate">{{ titleOf(at) }}</span>
      </button>
    </div>
    <Button
      variant="ghost"
      size="icon-sm"
      :disabled="!canAddTab"
      :title="t('run.sideChat.newTab')"
      :aria-label="t('run.sideChat.newTab')"
      @click="addTab"
    >
      <Plus class="h-3.5 w-3.5" />
    </Button>
    <Button
      variant="ghost"
      size="icon-sm"
      :disabled="!canMove"
      :title="moveTitle"
      :aria-label="inWindow ? t('run.dockToMain') : t('run.sideChat.openWindow')"
      @click="inWindow ? dock() : detach()"
    >
      <SquareArrowDownLeft v-if="inWindow" class="h-3.5 w-3.5" />
      <SquareArrowOutUpRight v-else class="h-3.5 w-3.5" />
    </Button>
    <Button variant="ghost" size="icon-sm" :title="t('run.sideChat.close')" :aria-label="t('run.sideChat.close')" @click="hide">
      <X class="h-3.5 w-3.5" />
    </Button>
  </div>

  <div v-if="tab" class="flex h-8 shrink-0 items-center gap-1 border-b border-border px-3">
    <SideChatTitle ref="titleEl" :tab="tab" :label="titleOf(tab)" />
    <DropdownMenu v-if="trashStep === 'confirm'" align="right" class="shrink-0">
      <template #trigger>
        <Button variant="ghost" size="icon-sm" :title="t('run.sideChat.actions')" :aria-label="t('run.sideChat.actions')">
          <MoreHorizontal class="h-3.5 w-3.5" />
        </Button>
      </template>
      <DropdownItem @click="onRename">
        <Pencil class="h-3.5 w-3.5" />{{ t('run.rename') }}
      </DropdownItem>
      <DropdownItem :disabled="!canAddToSession" :title="t('run.sideChat.addToSessionHint')" @click="addToSession">
        <ArrowLeftToLine class="h-3.5 w-3.5" />{{ t('run.sideChat.addToSession') }}
      </DropdownItem>
      <DropdownItem :disabled="!side" :title="t('run.sideChat.keepTip')" @click="keep">
        <SquarePlus class="h-3.5 w-3.5" />{{ t('run.sideChat.keep') }}
      </DropdownItem>
      <DropdownSeparator />
      <DropdownItem variant="destructive" @click="onTrash(tab)">
        <Trash2 class="h-3.5 w-3.5" />{{ t('run.sideChat.trash') }}
      </DropdownItem>
    </DropdownMenu>
    <Button
      v-else-if="trashStep === 'drop'"
      variant="ghost"
      size="icon-sm"
      :title="t('run.sideChat.closeTab')"
      :aria-label="t('run.sideChat.closeTab')"
      @click="onTrash(tab)"
    >
      <X class="h-3.5 w-3.5" />
    </Button>
  </div>
</template>
