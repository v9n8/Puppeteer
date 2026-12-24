import { createApp } from 'vue'
import { createPinia } from 'pinia'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { VueQueryPlugin } from '@tanstack/vue-query'
import router from './router'
import { i18n, setLocale } from './i18n'
import './assets/app.css'
import App from './App.vue'
import { installHomeEndKeys } from './lib/homeEndKeys'
import { installCloseWindowKey } from './lib/windowClose'
import { installFontPrefs } from './lib/appFonts'
import { installQuoteAppend } from './lib/quoteAppend'
import { installSideChatWindowEvents } from './lib/sideChatWindowHost'
import { installAppearanceSync } from './lib/appearanceSync'
import { installAnimationSync } from './lib/animationSync'
import { installLiveLogStaleWatch } from './lib/liveLogStale'
import { installGlobalErrorLogging } from './lib/globalErrors'
import { STREAM_LOG_DESKTOP } from './components/streamLogDesktop'
import { streamLogDesktop } from './components/streamLogDesktopParts'

installHomeEndKeys()
installCloseWindowKey()
installFontPrefs()
// Loading spinners / pulses of every Session and window turn on one beat.
installAnimationSync()

function currentWindowLabel(): string {
  try {
    return getCurrentWebviewWindow().label
  } catch {
    // Running outside the Tauri shell (no window metadata).
    return 'unknown'
  }
}

function mountApp() {
  const app = createApp(App)
  app.use(createPinia())
  app.use(router)
  app.use(i18n)
  app.use(VueQueryPlugin)
  // The run log's desktop-only parts (the phone controller renders it without them).
  app.provide(STREAM_LOG_DESKTOP, streamLogDesktop)
  // Before mount: an error while the first screen renders must be logged too.
  installGlobalErrorLogging(app, router, currentWindowLabel())
  app.mount('#app')
  // A quote from a file window may target a run no screen shows: it then goes
  // to the stored draft, so this can't wait for RunView to mount.
  void installQuoteAppend()
  // The side chat window (SE-41) hands its panel over and back on any screen of the main window.
  void installSideChatWindowEvents()
  // Theme / language changed in any window (Settings may be its own window).
  installAppearanceSync(setLocale)
  // A run's log file gained records (a conductor's cards) while no screen of
  // its project listened: opening it must read the file.
  installLiveLogStaleWatch()
  return app
}

mountApp()
