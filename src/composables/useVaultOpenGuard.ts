// "The secret notes vault is open in this window." Set by the Notes screen of the
// main window (components/notes/NotesWorkspace.vue) from the vault status, while the
// screen is shown and whatever its scope (Regular keeps the vault open); read by
// App.vue to keep the selection toolbar (Quote, Translate, Copy MD, Note)
// off, because the main window's webview also renders Session text and other
// pages, and a secret must never reach Translate or the clipboard shortcuts.
// Module state: each webview has its own copy.
import { readonly, ref } from 'vue'

const vaultOpenHere = ref(false)

export function setVaultOpenHere(open: boolean): void {
  vaultOpenHere.value = open
}

export function useVaultOpenGuard() {
  return { vaultOpenHere: readonly(vaultOpenHere) }
}
