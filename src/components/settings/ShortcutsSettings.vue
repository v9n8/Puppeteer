<script setup lang="ts">
// Settings → Shortcuts & quick commands: the menu's shortcuts and the ⌘K palette
// as two tabs. The tab is the model, so the URL (`?tab=`) holds it.
import { useId } from 'vue'
import { useI18n } from 'vue-i18n'
import CommandPaletteSettings from '@/components/CommandPaletteSettings.vue'
import KeymapSettings from '@/components/KeymapSettings.vue'
import { onTablistKeydown } from '@/lib/tablistKeys'

export type ShortcutsTab = 'palette' | 'keymap'

const TABS: ShortcutsTab[] = ['keymap', 'palette']

const { t } = useI18n()
const tab = defineModel<ShortcutsTab>('tab', { default: 'keymap' })
const uid = useId()
</script>

<template>
  <div class="space-y-4">
    <!-- eslint-disable-next-line vuejs-accessibility/interactive-supports-focus -- the tabs are the focus stops (roving tabindex); a focusable tablist would add a second Tab stop -->
    <div class="flex border-b border-border/60 text-xs font-medium" role="tablist" :aria-label="t('settings.sections.shortcuts')" @keydown="onTablistKeydown">
      <button
        v-for="id in TABS"
        :id="`${uid}-shortcuts-${id}`"
        :key="id"
        :data-settings-id="id === 'palette' ? 'shortcuts-palette' : 'shortcuts-keymap'"
        type="button"
        role="tab"
        :aria-selected="tab === id"
        :aria-controls="tab === id ? `${uid}-shortcuts-panel` : undefined"
        :tabindex="tab === id ? 0 : -1"
        class="h-8 px-3 transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        :class="tab === id ? 'text-foreground border-b-2 border-primary' : 'text-muted-foreground hover:text-foreground'"
        @click="tab = id"
      >
        {{ t(`settings.shortcuts.tabs.${id}`) }}
      </button>
    </div>

    <div :id="`${uid}-shortcuts-panel`" role="tabpanel" :aria-labelledby="`${uid}-shortcuts-${tab}`">
      <CommandPaletteSettings v-if="tab === 'palette'" />
      <KeymapSettings v-else />
    </div>
  </div>
</template>
