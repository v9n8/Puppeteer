<script setup lang="ts">
// Settings → Shortcuts & quick commands → Command palette: turn groups on / off and
// order them, review the pinned and hidden items. Each part has a button that says
// what it does; the two that empty a list ask first.
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { ArrowDown, ArrowUp, Command, Eye, EyeOff, Pin, PinOff, RotateCcw, Search } from 'lucide-vue-next'
import { Button, Card, InfoTip, Kbd, ToggleSwitch } from '@/components/ui'
import { IS_MAC, effectiveKeymap, isMenuActionBound, runMenuAction } from '@/lib/appMenu'
import {
  defaultPaletteConfig,
  moveGroup,
  resetPalettePart,
  setGroupEnabled,
  togglePinned,
  unhideItem,
  type PaletteConfig,
  type PaletteConfigPart,
} from '@/lib/commandPalette'
import { PALETTE_ACTION, formatAccelerator } from '@/lib/keymap'
import { useCommandPaletteStore } from '@/stores/commandPalette'
import { usePaletteItems } from '@/composables/usePaletteItems'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useConfirm } from '@/composables/useConfirm'

const { t } = useI18n()
const palette = useCommandPaletteStore()
const { items } = usePaletteItems()
const { toastError } = useFeatureErrorToast()
const { confirm } = useConfirm()

const config = computed(() => palette.config)
// Its keymap shortcut (Settings → Keyboard shortcuts), else the menu item.
const shortcut = computed(() => {
  const accel = effectiveKeymap().get(PALETTE_ACTION)
  return accel ? formatAccelerator(accel, IS_MAC) : `${t('menu.view')} → ${t('menu.commandPalette')}`
})

// Bound only while the palette is mounted: main window, feature on.
const canTry = computed(() => isMenuActionBound(PALETTE_ACTION))

// An id whose item is gone (a deleted project, a session not loaded yet) still
// shows, by its id, so it can be unpinned or shown again.
const labelOf = computed(() => new Map(items.value.map((i) => [i.id, i.label])))

const isDefault = (part: PaletteConfigPart) =>
  JSON.stringify(config.value[part]) === JSON.stringify(defaultPaletteConfig()[part])

// The box lists the items, so the user sees what goes before saying yes.
async function clearPart(part: 'pinned' | 'hidden') {
  const ids = config.value[part]
  const key = part === 'pinned' ? 'unpinAll' : 'unhideAll'
  const names = ids.map((id) => `• ${labelOf.value.get(id) ?? id}`).join('\n')
  const ok = await confirm({
    title: t(`palette.settings.${key}`),
    message: `${t(`palette.settings.${key}Ask`, { n: ids.length })}\n${names}`,
    confirmLabel: t(`palette.settings.${key}`),
    variant: 'primary',
  })
  if (ok) await save(resetPalettePart(config.value, part))
}

async function resetGroups() {
  const ok = await confirm({
    title: t('palette.settings.resetOrder'),
    message: t('palette.settings.resetOrderAsk'),
    confirmLabel: t('palette.settings.resetOrder'),
    variant: 'primary',
  })
  if (ok) await save(resetPalettePart(config.value, 'groups'))
}

async function save(next: PaletteConfig) {
  try {
    await palette.save(next)
  } catch (e) {
    toastError(e, { summary: t('errors.palette.saveFailed') })
  }
}
</script>

<template>
  <Card body-class="p-4 space-y-6">
    <template #header>
      <Command class="h-3.5 w-3.5 text-muted-foreground" />
      <span class="text-xs font-semibold">{{ t('palette.settings.title') }}</span>
      <InfoTip :text="t('palette.settings.help', { shortcut })" />
    </template>

    <!-- The palette's own box, as in the title bar: clicking it opens the real
         palette, so the tab shows what it configures instead of explaining it.
         A Settings pop-out has no palette (App.vue mounts it in the main window
         only), so there the box only shows the key. -->
    <section>
      <button
        type="button"
        class="flex w-full items-center gap-2 rounded-lg border border-input bg-card px-3 py-2 text-left text-muted-foreground transition-colors enabled:hover:bg-accent enabled:hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :disabled="!canTry"
        @click="runMenuAction(PALETTE_ACTION)"
      >
        <Search class="h-3.5 w-3.5 shrink-0" />
        <span class="min-w-0 flex-1 truncate text-sm">{{ t('palette.box') }}</span>
        <Kbd v-if="effectiveKeymap().has(PALETTE_ACTION)" class="shrink-0">{{ shortcut }}</Kbd>
        <span v-if="canTry" class="shrink-0 text-2xs font-medium text-primary">{{ t('palette.settings.tryIt') }}</span>
      </button>
    </section>

    <!-- Groups: on / off and order -->
    <section class="space-y-2">
      <div class="flex items-center gap-2">
        <h3 class="text-xs font-semibold text-foreground">{{ t('palette.settings.groups') }}</h3>
        <InfoTip :text="t('palette.settings.groupsHelp')" />
        <span class="flex-1" />
        <Button
          variant="outline"
          size="xs"
          :disabled="isDefault('groups')"
          :title="t('palette.settings.resetOrderTitle')"
          @click="resetGroups"
        >
          <RotateCcw class="h-3 w-3" />
          {{ t('palette.settings.resetOrder') }}
        </Button>
      </div>
      <div class="divide-y divide-border/60 rounded-lg border border-border/60">
        <div v-for="(g, i) in config.groups" :key="g.id" class="flex items-center gap-2 px-3 py-2">
          <span class="flex-1 truncate text-sm" :class="g.enabled ? 'text-foreground' : 'text-muted-foreground'">
            {{ t(`palette.group.${g.id}`) }}
          </span>
          <Button
            variant="ghost"
            size="icon-xs"
            :disabled="i === 0"
            :title="t('palette.settings.moveUp')"
            :aria-label="t('palette.settings.moveUp')"
            @click="save(moveGroup(config, g.id, -1))"
          >
            <ArrowUp class="h-3.5 w-3.5" />
          </Button>
          <Button
            variant="ghost"
            size="icon-xs"
            :disabled="i === config.groups.length - 1"
            :title="t('palette.settings.moveDown')"
            :aria-label="t('palette.settings.moveDown')"
            @click="save(moveGroup(config, g.id, 1))"
          >
            <ArrowDown class="h-3.5 w-3.5" />
          </Button>
          <ToggleSwitch
            :checked="g.enabled"
            :label="t(`palette.group.${g.id}`)"
            @toggle="save(setGroupEnabled(config, g.id, !g.enabled))"
          />
        </div>
      </div>
    </section>

    <!-- Pinned items, in pin order -->
    <section class="space-y-2">
      <div class="flex items-center gap-2">
        <h3 class="text-xs font-semibold text-foreground">{{ t('palette.settings.pinned') }}</h3>
        <InfoTip :text="t('palette.settings.pinnedHelp')" />
        <span class="flex-1" />
        <Button variant="outline" size="xs" :disabled="!config.pinned.length" @click="clearPart('pinned')">
          <PinOff class="h-3 w-3" />
          {{ t('palette.settings.unpinAll') }}
        </Button>
      </div>
      <p v-if="!config.pinned.length" class="flex items-center gap-1.5 text-2xs text-muted-foreground">
        <Pin class="h-3 w-3" />
        {{ t('palette.settings.pinnedEmpty') }}
      </p>
      <div v-else class="divide-y divide-border/60 rounded-lg border border-border/60">
        <div v-for="id in config.pinned" :key="id" class="flex items-center gap-2 px-3 py-1.5">
          <span class="flex-1 truncate text-sm" :class="labelOf.has(id) ? 'text-foreground' : 'italic text-muted-foreground'">
            {{ labelOf.get(id) ?? id }}
          </span>
          <Button
            variant="ghost"
            size="icon-xs"
            :title="t('palette.unpin')"
            :aria-label="t('palette.unpin')"
            @click="save(togglePinned(config, id))"
          >
            <PinOff class="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </section>

    <!-- Hidden items -->
    <section class="space-y-2">
      <div class="flex items-center gap-2">
        <h3 class="text-xs font-semibold text-foreground">{{ t('palette.settings.hidden') }}</h3>
        <InfoTip :text="t('palette.settings.hiddenHelp')" />
        <span class="flex-1" />
        <Button variant="outline" size="xs" :disabled="!config.hidden.length" @click="clearPart('hidden')">
          <Eye class="h-3 w-3" />
          {{ t('palette.settings.unhideAll') }}
        </Button>
      </div>
      <p v-if="!config.hidden.length" class="flex items-center gap-1.5 text-2xs text-muted-foreground">
        <EyeOff class="h-3 w-3" />
        {{ t('palette.settings.hiddenEmpty') }}
      </p>
      <div v-else class="divide-y divide-border/60 rounded-lg border border-border/60">
        <div v-for="id in config.hidden" :key="id" class="flex items-center gap-2 px-3 py-1.5">
          <span class="flex-1 truncate text-sm" :class="labelOf.has(id) ? 'text-foreground' : 'italic text-muted-foreground'">
            {{ labelOf.get(id) ?? id }}
          </span>
          <Button
            variant="ghost"
            size="icon-xs"
            :title="t('palette.settings.unhide')"
            :aria-label="t('palette.settings.unhide')"
            @click="save(unhideItem(config, id))"
          >
            <Eye class="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </section>
  </Card>
</template>
