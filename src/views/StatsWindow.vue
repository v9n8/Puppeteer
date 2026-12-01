<script setup lang="ts">
// THE Stats window (opened via lib/statsWindow, `?statsWindow=1`): the Stats
// screen on its own OS window, for users who keep usage in view beside a
// session or on a second monitor (lib/detachedScreens).
//
// It renders the very same StatsView in `windowed` mode — no fork; that mode
// only swaps "Open in new window" for "Move back to main window". It is its own
// webview with its own Pinia: projects and accounts load fresh here (StatsView's
// onMounted). The overlay hosts the screen relies on (reset / cleanup confirm
// dialog, toasts) are mounted here, like PrInboxWindow.
import { watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { ConfirmModal, ToastHost } from '@/components/ui'
import { refreshTray } from '@/lib/tray'
import StatsView from '@/views/StatsView.vue'

const { t, locale } = useI18n()

// Native title (and the menu-bar switcher's label) follows the app language,
// which App.vue applies once settings load.
watch(
  locale,
  async () => {
    const title = t('stats.title')
    document.title = title
    try {
      await getCurrentWindow().setTitle(title)
    } catch {
      /* outside the Tauri shell */
    }
    void refreshTray()
  },
  { immediate: true },
)
</script>

<template>
  <div class="app-shell flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
    <StatsView windowed class="min-h-0 flex-1" />
    <ConfirmModal />
    <ToastHost />
  </div>
</template>
